use super::*;

mod worktree_sort;

fn review_cache_fixture() -> (AppState, BTreeMap<PathBuf, BTreeSet<String>>) {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.branches = Loadable::Ready(Arc::new(
        ["feat/A", "feat/B"]
            .map(|name| gitcomet_core::domain::Branch {
                name: name.into(),
                target: CommitId("a".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .to_vec(),
    ));
    let pins = BTreeMap::from([(
        repo.spec.workdir.clone(),
        BTreeSet::from(["group:local:feat".into()]),
    )]);
    (
        AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        },
        pins,
    )
}

#[test]
fn review_search_edits_reuse_unfiltered_tree_and_pins() {
    let (state, pins) = review_cache_fixture();
    let collapsed = BTreeMap::from([(
        state.repos[0].spec.workdir.clone(),
        BTreeSet::from(["group:local:feat".into()]),
    )]);
    let mut cache = SidebarPresentationCache::default();
    let closed = build_sidebar_presentation(&mut cache, &state, &collapsed, &pins, "").unwrap();
    let first = build_sidebar_presentation(&mut cache, &state, &collapsed, &pins, "feat").unwrap();
    assert!(first.rows.len() > closed.rows.len());
    let tree = cache.projection.as_ref().unwrap().tree.clone();
    let raw_pins = cache.projection.as_ref().unwrap().pins.clone();
    let second =
        build_sidebar_presentation(&mut cache, &state, &collapsed, &pins, "feat/A").unwrap();
    assert!(second.match_count < first.match_count);
    assert!(
        Rc::ptr_eq(&tree, &cache.projection.as_ref().unwrap().tree),
        "query edits rebuilt the branch tree"
    );
    assert!(
        Rc::ptr_eq(&raw_pins, &cache.projection.as_ref().unwrap().pins),
        "query edits rebuilt pinned groups"
    );
    let restored = build_sidebar_presentation(&mut cache, &state, &collapsed, &pins, "").unwrap();
    assert_eq!(restored.rows, closed.rows);
}

#[test]
fn review_identical_repo_refresh_reuses_pins_and_row_keys() {
    let (mut state, pins) = review_cache_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let first = build_sidebar_presentation(&mut cache, &state, &empty, &pins, "").unwrap();
    let tree = cache.projection.as_ref().unwrap().tree.clone();
    state.repos[0].branches_rev += 1;
    state.repos[0].branch_sidebar_rev += 1;
    if let Loadable::Ready(branches) = &mut state.repos[0].branches {
        *branches = Arc::new(branches.as_ref().clone());
    }
    let second = build_sidebar_presentation(&mut cache, &state, &empty, &pins, "").unwrap();
    assert!(Rc::ptr_eq(&tree, &cache.projection.as_ref().unwrap().tree));
    assert!(
        Rc::ptr_eq(&first.pins, &second.pins),
        "unchanged refresh rebuilt pinned rows"
    );
    assert!(
        Rc::ptr_eq(&first.row_keys, &second.row_keys),
        "unchanged refresh reformatted every row key"
    );
}

/// The rows that are gaps.
fn gap_rows(p: &SidebarPresentation) -> Vec<usize> {
    p.rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, BranchSidebarRow::SectionSpacer))
        .map(|(ix, _)| ix)
        .collect()
}

/// Where gaps belong: right above each section header that follows rows. A
/// header under an empty or folded section's header has none.
fn expected_gap_rows(p: &SidebarPresentation) -> Vec<usize> {
    let sections = &p.structure.sections;
    sections
        .iter()
        .filter(|section| {
            (0..**section)
                .rev()
                .find(|ix| !matches!(p.rows[*ix], BranchSidebarRow::SectionSpacer))
                .is_some_and(|above| !sections.contains(&above))
        })
        .map(|section| section - 1)
        .collect()
}

#[test]
fn section_gaps_separate_a_sections_rows_from_the_next_header() {
    let (state, pins) = review_cache_fixture();
    let empty = BTreeMap::new();
    let gaps = |p: &SidebarPresentation| {
        let gaps = gap_rows(p);
        assert_eq!(gaps, expected_gap_rows(p));
        assert_eq!(
            p.row_keys.iter().collect::<BTreeSet<_>>().len(),
            p.row_keys.len()
        );
        gaps
    };
    let plain = build_sidebar_presentation(
        &mut SidebarPresentationCache::default(),
        &state,
        &empty,
        &empty,
        "",
    )
    .unwrap();
    assert!(matches!(
        plain.rows[0],
        BranchSidebarRow::WorktreesHeader { .. }
    ));
    assert!(plain.structure.sections.len() > 1);
    assert_eq!(
        gaps(&plain).len(),
        plain.structure.sections.len() - 2,
        "none above the first header, and none under the empty Remote Branches"
    );
    assert!(!matches!(
        plain.rows.last(),
        Some(BranchSidebarRow::SectionSpacer)
    ));

    let pinned = build_sidebar_presentation(
        &mut SidebarPresentationCache::default(),
        &state,
        &empty,
        &pins,
        "",
    )
    .unwrap();
    assert!(!pinned.pins.is_empty());
    assert_eq!(pinned.structure.sections[0], pinned.pins.len() + 1);
    assert_eq!(
        gaps(&pinned).len(),
        pinned.structure.sections.len() - 1,
        "one under the pins too"
    );

    let filtered = build_sidebar_presentation(
        &mut SidebarPresentationCache::default(),
        &state,
        &empty,
        &empty,
        "feat/A",
    )
    .unwrap();
    gaps(&filtered);

    let rail = build_sidebar_presentation_scoped(
        &mut SidebarPresentationCache::default(),
        &state,
        &empty,
        &pins,
        &Default::default(),
        "",
        Default::default(),
        Some(branch_sidebar::local_section_storage_key()),
        None,
    )
    .unwrap();
    assert!(
        !rail
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::SectionSpacer))
    );
}

#[test]
fn review_sidebar_requests_follow_the_visible_top_level_sections() {
    let (state, _) = review_cache_fixture();
    let request =
        |expanded| sidebar_data_request(&BTreeSet::new(), expanded, "", None, |_, _| true);
    let hidden = request(false);
    assert!(!hidden.submodules && !hidden.stashes);
    let visible = request(true);
    let rows = branch_sidebar::expanded_sidebar_rows(
        &state.repos[0],
        &BTreeSet::new(),
        &Default::default(),
        "",
        &mut Default::default(),
    );
    assert!(rows.iter().any(|row| matches!(
        row,
        BranchSidebarRow::SubmodulesHeader {
            collapsed: false,
            ..
        }
    )));
    assert!(rows.iter().any(|row| matches!(
        row,
        BranchSidebarRow::StashHeader {
            collapsed: false,
            ..
        }
    )));
    assert!(
        visible.submodules && visible.stashes,
        "the expanded sidebar must load its open sections"
    );
}

/// The fixture with three tags and two stashes loaded.
fn foldable_fixture() -> AppState {
    let (mut state, _) = review_cache_fixture();
    let repo = &mut state.repos[0];
    repo.tags = Loadable::Ready(Arc::new(
        ["v1", "v2", "v3"]
            .map(|name| gitcomet_core::domain::Tag {
                name: name.into(),
                target: CommitId("a".into()),
                created: None,
            })
            .to_vec(),
    ));
    repo.stashes = Loadable::Ready(Arc::new(
        [0, 1]
            .map(|index| gitcomet_core::domain::StashEntry {
                index,
                id: CommitId(format!("{index:040x}").into()),
                message: format!("On main: stash {index}").into(),
                created_at: None,
            })
            .to_vec(),
    ));
    state
}

fn folded(state: &AppState, sections: &[&str]) -> BTreeMap<PathBuf, BTreeSet<String>> {
    BTreeMap::from([(
        state.repos[0].spec.workdir.clone(),
        sections
            .iter()
            .map(|key| branch_sidebar::section_fold_storage_key(key))
            .collect(),
    )])
}

fn item_counts(presentation: &SidebarPresentation) -> (usize, usize, usize) {
    let count = |wanted: fn(&BranchSidebarRow) -> bool| {
        presentation.rows.iter().filter(|row| wanted(row)).count()
    };
    (
        count(|row| matches!(row, BranchSidebarRow::Branch { .. })),
        count(|row| matches!(row, BranchSidebarRow::StashItem { .. })),
        count(|row| matches!(row, BranchSidebarRow::TagItem { .. })),
    )
}

#[test]
fn a_folded_section_shows_only_its_header_until_search_or_the_flyout_asks() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let local = branch_sidebar::local_section_storage_key();
    let stash = branch_sidebar::stash_section_storage_key();
    let tags = branch_sidebar::tags_section_storage_key();
    let mut cache = SidebarPresentationCache::default();
    let open = build_sidebar_presentation(&mut cache, &state, &empty, &empty, "").unwrap();
    assert_eq!(item_counts(&open), (2, 2, 3));

    let folds = folded(&state, &[local, stash, tags]);
    let mut cache = SidebarPresentationCache::default();
    let shut = build_sidebar_presentation(&mut cache, &state, &folds, &empty, "").unwrap();
    assert_eq!(item_counts(&shut), (0, 0, 0));
    assert_eq!(
        shut.structure.sections.len(),
        open.structure.sections.len(),
        "every header stays"
    );
    assert_eq!(shut.heights.len(), shut.rows.len());
    assert!(shut.rows.len() < open.rows.len());

    // A query looks inside folded sections without unfolding them for good.
    for (query, found) in [
        ("feat/A", (1, 0, 0)),
        ("stash 1", (0, 1, 0)),
        ("v2", (0, 0, 1)),
    ] {
        let searched =
            build_sidebar_presentation(&mut cache, &state, &folds, &empty, query).unwrap();
        assert_eq!(item_counts(&searched), found, "{query}");
    }
    let shut = build_sidebar_presentation(&mut cache, &state, &folds, &empty, "").unwrap();
    assert_eq!(item_counts(&shut), (0, 0, 0));

    // The rail's flyout shows a section the sidebar has folded.
    for (scope, shown) in [(local, (2, 0, 0)), (stash, (0, 2, 0)), (tags, (0, 0, 3))] {
        let flyout = build_sidebar_presentation_scoped(
            &mut cache,
            &state,
            &folds,
            &empty,
            &Default::default(),
            "",
            Default::default(),
            Some(scope),
            None,
        )
        .unwrap();
        assert_eq!(item_counts(&flyout), shown, "{scope}");
        assert!(
            flyout.structure.sections.is_empty(),
            "the flyout draws no section header to click"
        );
    }
    let shut = build_sidebar_presentation(&mut cache, &state, &folds, &empty, "").unwrap();
    assert_eq!(
        item_counts(&shut),
        (0, 0, 0),
        "back in the sidebar it is folded"
    );
}

#[test]
fn a_folded_lazy_section_is_not_requested_until_it_unfolds() {
    let stash = branch_sidebar::stash_section_storage_key();
    let tags = branch_sidebar::tags_section_storage_key();
    let submodules = branch_sidebar::submodules_section_storage_key();
    let searched = |folds: &[&str], expanded_visible, query: &str| {
        let collapsed = folds
            .iter()
            .map(|key| branch_sidebar::section_fold_storage_key(key))
            .collect();
        sidebar_data_request(&collapsed, expanded_visible, query, None, |_, _| true)
    };
    let request = |folds: &[&str], expanded_visible| searched(folds, expanded_visible, "");
    let all = request(&[], true);
    assert!(all.worktrees && all.submodules && all.stashes && all.tags);
    let one = request(&[stash], true);
    assert!(!one.stashes, "a folded section asks for nothing");
    assert!(one.submodules && one.tags, "the open ones still load");
    let none = request(&[stash, tags, submodules], true);
    assert!(!none.stashes && !none.tags && !none.submodules);
    // A live search looks inside folded sections, so it asks for their data.
    let live = searched(&[stash, tags, submodules], true, " v1 ");
    assert!(live.stashes && live.tags && live.submodules);
    assert!(!searched(&[tags], true, "  ").tags, "blank is no search");
    // The rail goes by its own keys, whatever the sidebar folded.
    let rail = request(&[stash], false);
    assert!(!rail.stashes && !rail.tags && !rail.submodules);
}

/// The hidden set holding `sections`.
fn hiding(sections: &[&str]) -> SidebarPreferences {
    SidebarPreferences::hiding(sections.iter().map(|key| key.to_string()).collect())
}

fn build_hiding(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    pins: &BTreeMap<PathBuf, BTreeSet<String>>,
    hidden: &SidebarPreferences,
    query: &str,
) -> SidebarPresentation {
    build_sidebar_presentation_scoped(
        cache,
        state,
        &BTreeMap::new(),
        pins,
        hidden,
        query,
        Default::default(),
        None,
        None,
    )
    .unwrap()
}

fn has_section(presentation: &SidebarPresentation, key: &str) -> bool {
    presentation.structure.headers.contains_key(key)
}

#[test]
fn a_hidden_section_has_no_rows_and_a_search_does_not_look_in_it() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let local = branch_sidebar::local_section_storage_key();
    let stash = branch_sidebar::stash_section_storage_key();
    let tags = branch_sidebar::tags_section_storage_key();
    let mut cache = SidebarPresentationCache::default();
    let all = build_hiding(&mut cache, &state, &empty, &hiding(&[]), "");
    assert_eq!(item_counts(&all), (2, 2, 3));

    // One cache serves every hidden set: a change rebuilds the list.
    let hidden = hiding(&[stash, tags]);
    let some = build_hiding(&mut cache, &state, &empty, &hidden, "");
    assert_eq!(item_counts(&some), (2, 0, 0));
    assert!(!has_section(&some, stash) && !has_section(&some, tags));
    assert!(has_section(&some, local));
    assert_eq!(
        some.structure.sections.len(),
        all.structure.sections.len() - 2,
        "a hidden section has no header"
    );
    assert_eq!(
        gap_rows(&some),
        expected_gap_rows(&some),
        "and leaves no gap behind"
    );
    assert_eq!(some.heights.len(), some.rows.len());
    assert!(
        !some.rows.contains(&BranchSidebarRow::AllSectionsHidden),
        "sections are still shown, so nothing says they are hidden"
    );
    let again = build_hiding(&mut cache, &state, &empty, &hiding(&[stash, tags]), "");
    assert!(
        Rc::ptr_eq(&some.rows, &again.rows),
        "an equal set reuses the list"
    );

    // Hidden means gone: a query finds nothing there.
    for (query, found) in [
        ("feat/A", (1, 0, 0)),
        ("stash 1", (0, 0, 0)),
        ("v2", (0, 0, 0)),
    ] {
        let searched = build_hiding(&mut cache, &state, &empty, &hidden, query);
        assert_eq!(item_counts(&searched), found, "{query}");
        assert_eq!(searched.match_count, found.0, "{query}");
    }

    // Showing a section again brings its rows back.
    let back = build_hiding(&mut cache, &state, &empty, &hiding(&[tags]), "");
    assert_eq!(item_counts(&back), (2, 2, 0));
}

#[test]
fn a_hidden_section_is_not_requested_but_worktrees_always_are() {
    let stash = branch_sidebar::stash_section_storage_key();
    let tags = branch_sidebar::tags_section_storage_key();
    let submodules = branch_sidebar::submodules_section_storage_key();
    let worktrees = branch_sidebar::SidebarSection::Worktrees.storage_key();
    let rail_open = [stash, tags, submodules]
        .into_iter()
        .filter_map(branch_sidebar::expanded_default_section_storage_key)
        .collect();
    let request = |hidden: &[&str], expanded_visible, query: &str| {
        sidebar_data_request(&rail_open, expanded_visible, query, None, |_, key| {
            !hidden.contains(&key)
        })
    };
    for expanded_visible in [true, false] {
        let all = request(&[], expanded_visible, "");
        assert!(all.worktrees && all.submodules && all.stashes && all.tags);
        let some = request(&[stash, tags, worktrees], expanded_visible, "");
        assert!(!some.stashes && !some.tags, "{some:?}");
        assert!(some.submodules, "a shown section still loads");
        assert!(
            some.worktrees,
            "branch rows badge their worktrees with the section hidden"
        );
        let none = request(&[stash, tags, submodules], expanded_visible, "v1");
        assert!(
            !none.stashes && !none.tags && !none.submodules,
            "a search does not load what is hidden: {none:?}"
        );
    }
}

#[test]
fn branch_rows_keep_their_worktree_badges_with_worktrees_hidden() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    let state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let hidden = hiding(&[branch_sidebar::SidebarSection::Worktrees.storage_key()]);
    let presentation = build_hiding(
        &mut SidebarPresentationCache::default(),
        &state,
        &BTreeMap::new(),
        &hidden,
        "",
    );
    assert!(!presentation.rows.iter().any(|row| matches!(
        row,
        BranchSidebarRow::WorktreesHeader { .. } | BranchSidebarRow::WorktreeItem { .. }
    )));
    assert_eq!(
        presentation.worktree_badges.listed_path("feature"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
}

#[test]
fn with_every_section_hidden_the_list_says_so_under_the_pins() {
    let (state, pins) = review_cache_fixture();
    let every: Vec<&str> = [
        branch_sidebar::SidebarSection::Worktrees.storage_key(),
        branch_sidebar::local_section_storage_key(),
        branch_sidebar::remote_section_storage_key(),
        branch_sidebar::submodules_section_storage_key(),
        branch_sidebar::SidebarSection::Annex.storage_key(),
        branch_sidebar::stash_section_storage_key(),
        branch_sidebar::tags_section_storage_key(),
    ]
    .to_vec();
    let all_hidden = BranchSidebarRow::AllSectionsHidden;
    let mut cache = SidebarPresentationCache::default();
    let p = build_hiding(&mut cache, &state, &BTreeMap::new(), &hiding(&every), "");
    assert_eq!(
        *p.rows,
        *std::slice::from_ref(&all_hidden),
        "one row: the card"
    );
    assert_eq!(*p.heights, [branch_sidebar::RowHeight::Card]);
    assert!(p.structure.sections.is_empty());

    // Hiding Local Branches leaves the pinned branches in place.
    let mut cache = SidebarPresentationCache::default();
    let p = build_hiding(&mut cache, &state, &pins, &hiding(&every), "");
    assert!(!p.pins.is_empty());
    assert_eq!(p.rows.len(), p.pins.len() + 1);
    assert_eq!(p.rows.last(), Some(&all_hidden));

    // One shown section, and the card is gone.
    let p = build_hiding(&mut cache, &state, &pins, &hiding(&every[1..]), "");
    assert!(!p.rows.contains(&all_hidden));
    assert_eq!(p.structure.sections.len(), 1);
}

#[test]
fn scoped_flyout_keeps_nested_folder_state_and_shares_section_rows() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.branches = Loadable::Ready(Arc::new(
        ["main", "feat/A"]
            .map(|name| gitcomet_core::domain::Branch {
                name: name.into(),
                target: CommitId("a".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .to_vec(),
    ));
    let state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let scope = branch_sidebar::local_section_storage_key();
    let collapsed = BTreeMap::from([(
        PathBuf::from("/tmp/repo"),
        BTreeSet::from([scope.to_owned(), "group:local:feat".into()]),
    )]);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let expanded = build_sidebar_presentation(&mut cache, &state, &collapsed, &empty, "").unwrap();
    assert!(
        expanded
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "main"))
    );
    let scoped = build_sidebar_presentation_scoped(
        &mut cache,
        &state,
        &collapsed,
        &empty,
        &Default::default(),
        "",
        Default::default(),
        Some(scope),
        None,
    )
    .unwrap();
    assert!(
        scoped
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "main"))
    );
    assert!(scoped.rows.iter().any(|row| matches!(row, BranchSidebarRow::GroupHeader { path, collapsed: true, .. } if path == "feat")));
    assert!(
        !scoped
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "feat/A"))
    );
    let cached = build_sidebar_presentation_scoped(
        &mut cache,
        &state,
        &collapsed,
        &empty,
        &Default::default(),
        "",
        Default::default(),
        Some(scope),
        None,
    )
    .unwrap();
    assert!(Rc::ptr_eq(&scoped.rows, &cached.rows));
    let expanded = build_sidebar_presentation(&mut cache, &state, &collapsed, &empty, "").unwrap();
    assert!(
        expanded
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "main"))
    );
    assert!(
        !expanded
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "feat/A"))
    );
}

#[test]
fn combined_pins_keep_distinct_identity_and_share_filtered_group_context() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.branches = Loadable::Ready(Arc::new(
        ["feat/A", "feat/B"]
            .map(|name| gitcomet_core::domain::Branch {
                name: name.into(),
                target: CommitId("a".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .to_vec(),
    ));
    let state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let pins = BTreeMap::from([(
        PathBuf::from("/tmp/repo"),
        BTreeSet::from(["local:feat/A".into(), "group:local:feat".into()]),
    )]);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let p = build_sidebar_presentation(&mut cache, &state, &empty, &pins, "").unwrap();
    assert_eq!(p.pins.len(), 4);
    assert_eq!(p.structure.pin_roots.len(), 2);
    let copies: Vec<_> = p
        .rows
        .iter()
        .enumerate()
        .filter_map(|(ix, row)| match row {
            BranchSidebarRow::Branch { name, .. } if name == "feat/A" => {
                Some(p.row_keys[ix].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(copies.len(), 3);
    assert_eq!(copies.iter().collect::<BTreeSet<_>>().len(), 3);
    assert!(p.structure.headers["group:local:feat"] >= p.pins.len());
    let options = TextSearchOptions {
        regex: true,
        match_case: true,
        ..Default::default()
    };
    let filtered = build_sidebar_presentation_scoped(
        &mut cache,
        &state,
        &empty,
        &pins,
        &Default::default(),
        "A$",
        options,
        None,
        None,
    )
    .unwrap();
    assert_eq!(filtered.pins.len(), 3);
    assert_eq!(filtered.match_count, 3);
    let again = build_sidebar_presentation_scoped(
        &mut cache,
        &state,
        &empty,
        &pins,
        &Default::default(),
        "A$",
        options,
        None,
        None,
    )
    .unwrap();
    assert!(Rc::ptr_eq(&filtered.rows, &again.rows));
    assert!(Rc::ptr_eq(&filtered.search, &again.search));
    let closed = BTreeMap::from([(
        PathBuf::from("/tmp/repo"),
        BTreeSet::from(["group:local:feat".into()]),
    )]);
    let closed = build_sidebar_presentation(
        &mut SidebarPresentationCache::default(),
        &state,
        &closed,
        &pins,
        "",
    )
    .unwrap();
    assert_eq!(closed.pins.len(), 2);
    assert_eq!(
        closed.structure.pin_roots.len(),
        2,
        "closed groups remain pinned roots"
    );
}

fn repo_state(id: RepoId, path: &str) -> RepoState {
    RepoState::new_opening(
        id,
        gitcomet_core::domain::RepoSpec {
            workdir: PathBuf::from(path),
        },
    )
}

fn worktree_branch_for_path(rows: &[BranchSidebarRow], path: &str) -> Option<String> {
    rows.iter().find_map(|row| match row {
        BranchSidebarRow::WorktreeItem {
            path: row_path,
            branch: Some(branch),
            ..
        } if row_path == &PathBuf::from(path) => Some(branch.to_string()),
        _ => None,
    })
}

#[test]
fn filtered_rows_and_worktree_badges_reuse_data_until_their_sources_change() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/feature"),
        head: None,
        branch: Some("feature/old".into()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    let mut open = repo_state(RepoId(2), "/tmp/feature");
    open.head_branch = Loadable::Ready("feature/old".into());
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo, open],
        ..AppState::test_default()
    };
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let initial =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "feature").unwrap();
    // Diff and diagnostic updates must not rebuild long sidebar lists or
    // re-index all worktrees, including when a filter is active.
    state.repos[0].diff_state.diff_state_rev += 1;
    let unchanged =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "feature").unwrap();
    assert!(Rc::ptr_eq(&initial.rows, &unchanged.rows));
    assert!(Arc::ptr_eq(
        &initial.worktree_badges.checkouts,
        &unchanged.worktree_badges.checkouts,
    ));

    assert!(Arc::ptr_eq(
        &initial.worktree_badges.sync_by_branch,
        &unchanged.worktree_badges.sync_by_branch,
    ));

    state.repos[1].head_branch = Loadable::Ready("feature/new".into());
    let changed_head =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "feature").unwrap();
    assert!(Rc::ptr_eq(&initial.rows, &changed_head.rows));
    assert!(
        changed_head
            .worktree_badges
            .active_path("feature/old")
            .is_none()
    );
    assert_eq!(
        changed_head.worktree_badges.active_path("feature/new"),
        Some(&PathBuf::from("/tmp/feature"))
    );

    state.repos[0].branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: "feature/new".into(),
        target: CommitId("b".into()),
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "feature/new".into(),
        }),
        divergence: Some(gitcomet_core::domain::UpstreamDivergence {
            ahead: 4,
            behind: 13,
        }),
        publication: Default::default(),
        committed_at: None,
    }]));
    state.repos[0].branches_rev += 1;
    let with_sync =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "feature").unwrap();
    let marks = with_sync.worktree_badges.sync_marks("feature/new").unwrap();
    assert_eq!(marks.0, std::num::NonZeroU32::new(4));
    assert_eq!(marks.1, std::num::NonZeroU32::new(13));

    state.repos[0].worktrees = Loadable::Ready(Arc::new(Vec::new()));
    state.repos[0].worktrees_rev += 1;
    let refreshed =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "feature").unwrap();
    assert!(!Rc::ptr_eq(&with_sync.rows, &refreshed.rows));
    assert!(
        refreshed
            .worktree_badges
            .sync_marks("feature/new")
            .is_none()
    );
    assert!(
        refreshed
            .worktree_badges
            .listed_path("feature/old")
            .is_none()
    );
    assert!(
        refreshed
            .worktree_badges
            .active_path("feature/new")
            .is_none()
    );

    let different_query =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "another").unwrap();
    assert!(!Rc::ptr_eq(&refreshed.rows, &different_query.rows));
    state.active_repo = Some(RepoId(2));
    let different_repo =
        build_sidebar_presentation(&mut cache, &state, &empty, &empty, "another").unwrap();
    assert!(!Rc::ptr_eq(&different_query.rows, &different_repo.rows));
}

#[test]
fn sidebar_data_request_always_requests_worktrees() {
    let request = sidebar_data_request(&BTreeSet::new(), false, "", None, |_, _| true);
    assert!(request.worktrees);
    assert!(!request.submodules);
    assert!(!request.stashes);
}

#[test]
fn sidebar_data_request_respects_repo_collapse_state() {
    let collapsed_items = BTreeSet::from([
        branch_sidebar::expanded_default_section_storage_key(
            branch_sidebar::submodules_section_storage_key(),
        )
        .expect("submodules should support explicit expansion"),
        branch_sidebar::expanded_default_section_storage_key(
            branch_sidebar::stash_section_storage_key(),
        )
        .expect("stash should support explicit expansion"),
    ]);
    let request = sidebar_data_request(&collapsed_items, false, "", None, |_, _| true);
    assert!(request.worktrees);
    assert!(request.submodules);
    assert!(request.stashes);
}

#[test]
fn sidebar_data_request_requests_tags_when_visible_or_expanded() {
    let tags =
        |collapsed, visible| sidebar_data_request(&collapsed, visible, "", None, |_, _| true).tags;
    assert!(tags(BTreeSet::new(), true));
    assert!(!tags(BTreeSet::new(), false));
    assert!(tags(
        BTreeSet::from(["expanded:section:tags".into()]),
        false
    ));
}

#[test]
fn build_sidebar_presentation_reloads_worktree_row_branch_after_worktree_refresh() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature/old".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;
    repo.branch_sidebar_rev = 1;
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let expanded_worktrees = branch_sidebar::expanded_default_section_storage_key(
        branch_sidebar::SidebarSection::Worktrees.storage_key(),
    )
    .expect("worktrees should support explicit expansion");
    let collapsed_items = BTreeMap::from([(
        PathBuf::from("/tmp/repo"),
        BTreeSet::from([expanded_worktrees]),
    )]);
    let mut cache = SidebarPresentationCache::default();

    let initial =
        build_sidebar_presentation(&mut cache, &state, &collapsed_items, &BTreeMap::new(), "")
            .expect("initial sidebar presentation");
    assert_eq!(
        worktree_branch_for_path(initial.rows.as_ref(), "/tmp/repo-feature"),
        Some("feature/old".to_string())
    );

    state.repos[0].worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature/new".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    state.repos[0].worktrees_rev = state.repos[0].worktrees_rev.wrapping_add(1);
    state.repos[0].branch_sidebar_rev = state.repos[0].branch_sidebar_rev.wrapping_add(1);

    let refreshed =
        build_sidebar_presentation(&mut cache, &state, &collapsed_items, &BTreeMap::new(), "")
            .expect("refreshed sidebar presentation");
    assert_eq!(
        worktree_branch_for_path(refreshed.rows.as_ref(), "/tmp/repo-feature"),
        Some("feature/new".to_string())
    );
}

/// A repository's own worktree is the one row the badge index leaves out, so
/// the index changes meaning when `set_spec` moves `spec.workdir` under it.
#[test]
fn worktree_badge_cache_follows_a_repositorys_workdir_moving() {
    let worktrees = Arc::new(vec![
        gitcomet_core::domain::Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo"),
            head: None,
            branch: Some("main".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
            locked: None,
        },
        gitcomet_core::domain::Worktree {
            bare: false,
            path: PathBuf::from("/tmp/repo-feature"),
            head: None,
            branch: Some("feature".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
            locked: None,
        },
    ]);
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::clone(&worktrees));
    repo.worktrees_rev = 1;
    let mut state = AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let mut cache = SidebarPresentationCache::default();

    let badges = worktree_badges_cached(
        &mut cache.worktree_badges,
        &state.repos[0],
        state.repos.as_slice(),
    );
    assert!(badges.listed_path("main").is_none(), "the repo's own row");
    assert_eq!(
        badges.listed_path("feature"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
    let fingerprint = cache
        .active_worktree_badges_fingerprint(ActiveRepoIndex::default().get(&state), &state.repos);

    // The same worktree list, the same open repositories -- only the
    // repository's own path moved.
    state.repos[0].spec.workdir = PathBuf::from("/tmp/repo-feature");
    assert!(matches!(
        &state.repos[0].worktrees,
        Loadable::Ready(current) if Arc::ptr_eq(current, &worktrees)
    ));

    let badges = worktree_badges_cached(
        &mut cache.worktree_badges,
        &state.repos[0],
        state.repos.as_slice(),
    );
    assert_eq!(
        badges.listed_path("main"),
        Some(&PathBuf::from("/tmp/repo")),
        "the old workdir's row is a listed workspace now"
    );
    assert!(
        badges.listed_path("feature").is_none(),
        "and the new one is the repository itself"
    );
    assert_ne!(
        fingerprint,
        cache.active_worktree_badges_fingerprint(
            ActiveRepoIndex::default().get(&state),
            &state.repos
        ),
        "the sidebar has to repaint for it"
    );
}

#[test]
fn a_parked_tab_stays_open_but_its_cached_head_yields_to_the_worktree_listing() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    let path = PathBuf::from("/tmp/repo-feature");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: path.clone(),
        head: None,
        branch: Some("fresh".into()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    let mut linked = repo_state(RepoId(2), "/tmp/repo-feature");
    linked.head_branch = Loadable::Ready("cached".into());
    let mut cache = None;
    let live = worktree_badges_cached(&mut cache, &repo, std::slice::from_ref(&linked));
    assert_eq!(live.active_path("cached"), Some(&path));

    linked.set_backend_parked_for_test(true);
    let parked = worktree_badges_cached(&mut cache, &repo, std::slice::from_ref(&linked));
    assert_eq!(parked.active_path("fresh"), Some(&path));
    assert!(parked.active_path("cached").is_none());
    assert_eq!(
        parked.checkouts.checked_out_at(&repo, "fresh"),
        Some(path.clone())
    );
    assert!(parked.checkouts.checked_out_at(&repo, "cached").is_none());
    assert_ne!(parked.active_fingerprint, live.active_fingerprint);
    linked.head_branch = Loadable::Ready("HEAD".into());
    linked.detached_head_commit = Some(CommitId("stale".into()));
    assert_eq!(
        WorktreeBadgeIndex::for_state(&repo, &[linked]).listed_path("fresh"),
        Some(&path)
    );
}

#[test]
fn worktree_badge_index_returns_none_for_unknown_branch() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert!(index.listed_path("nonexistent").is_none());
    assert!(index.active_path("nonexistent").is_none());
}

#[test]
fn worktree_badge_index_returns_path_for_listed_worktree() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert_eq!(
        index.listed_path("feature"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
}

#[test]
fn worktree_badge_index_active_path_returns_none_when_no_open_repo_matches() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert!(index.active_path("feature").is_none());
}

#[test]
fn worktree_badge_index_active_path_returns_when_open_repo_matches_workdir() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature/listed".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;

    let mut open_repo = repo_state(RepoId(2), "/tmp/repo-feature");
    open_repo.head_branch = Loadable::Ready("feature/listed".to_string());
    open_repo.head_branch_rev = 1;

    let index = WorktreeBadgeIndex::for_state(&repo, &[open_repo]);

    assert_eq!(
        index.active_path("feature/listed"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
}

#[test]
fn bare_mode_changes_invalidate_cached_active_checkout_badges() {
    let mut repo = repo_state(RepoId(1), "/tmp/bare-badge-cache");
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready("main".into());
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: repo.spec.workdir.clone(),
        head: None,
        branch: Some("main".into()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    let mut cache = None;
    assert!(
        worktree_badges_cached(&mut cache, &repo, &[repo.clone()])
            .active_path("main")
            .is_some()
    );
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
    assert!(
        worktree_badges_cached(&mut cache, &repo, &[repo.clone()])
            .active_path("main")
            .is_none()
    );
}

#[test]
fn worktree_badge_index_built_with_error_worktrees_returns_empty_maps() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Error("failed to load".into());

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert!(index.listed_path("feature").is_none());
    assert!(index.active_path("feature").is_none());
}

#[test]
fn worktree_badge_index_built_with_loading_worktrees_returns_empty_maps() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Loading;

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert!(index.listed_path("feature").is_none());
    assert!(index.active_path("feature").is_none());
}

#[test]
fn worktree_badge_index_built_with_not_loaded_worktrees_returns_empty_maps() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::NotLoaded;

    let index = WorktreeBadgeIndex::for_state(&repo, &[]);

    assert!(index.listed_path("feature").is_none());
    assert!(index.active_path("feature").is_none());
}

#[test]
fn build_sidebar_presentation_includes_worktree_badges_when_worktrees_loaded() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;
    repo.branch_sidebar_rev = 1;
    let state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let mut cache = SidebarPresentationCache::default();

    let presentation =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("sidebar presentation");

    assert_eq!(
        presentation.worktree_badges.listed_path("feature"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
}

#[test]
fn build_sidebar_presentation_clears_worktree_badges_when_worktrees_become_error() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;
    repo.branch_sidebar_rev = 1;
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let mut cache = SidebarPresentationCache::default();

    state.repos[0].worktrees = Loadable::Error("failed to load".into());
    state.repos[0].worktrees_rev = state.repos[0].worktrees_rev.wrapping_add(1);
    state.repos[0].branch_sidebar_rev = state.repos[0].branch_sidebar_rev.wrapping_add(1);

    let presentation =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("sidebar presentation");

    assert!(
        presentation
            .worktree_badges
            .listed_path("feature")
            .is_none()
    );
}

#[test]
fn build_sidebar_presentation_updates_worktree_badges_after_worktree_change() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature/old".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;
    repo.branch_sidebar_rev = 1;
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let mut cache = SidebarPresentationCache::default();

    let initial =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("initial sidebar presentation");
    assert_eq!(
        initial.worktree_badges.listed_path("feature/old"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );

    state.repos[0].worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature/new".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    state.repos[0].worktrees_rev = state.repos[0].worktrees_rev.wrapping_add(1);
    state.repos[0].branch_sidebar_rev = state.repos[0].branch_sidebar_rev.wrapping_add(1);

    let refreshed =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("refreshed sidebar presentation");

    assert!(
        refreshed
            .worktree_badges
            .listed_path("feature/old")
            .is_none()
    );
    assert_eq!(
        refreshed.worktree_badges.listed_path("feature/new"),
        Some(&PathBuf::from("/tmp/repo-feature"))
    );
}

#[test]
fn build_sidebar_presentation_removes_badge_when_worktree_becomes_detached() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: Some("feature".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    repo.worktrees_rev = 1;
    repo.branch_sidebar_rev = 1;
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let mut cache = SidebarPresentationCache::default();

    let initial =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("initial sidebar presentation");
    assert!(initial.worktree_badges.listed_path("feature").is_some());

    state.repos[0].worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: PathBuf::from("/tmp/repo-feature"),
        head: None,
        branch: None,
        detached: true,
        last_activity: None,
        missing: false,
        locked: None,
    }]));
    state.repos[0].worktrees_rev = state.repos[0].worktrees_rev.wrapping_add(1);
    state.repos[0].branch_sidebar_rev = state.repos[0].branch_sidebar_rev.wrapping_add(1);

    let refreshed =
        build_sidebar_presentation(&mut cache, &state, &BTreeMap::new(), &BTreeMap::new(), "")
            .expect("refreshed sidebar presentation");

    assert!(refreshed.worktree_badges.listed_path("feature").is_none());
}

/// Every rebuild lists every tag, and ordering 20k names takes longer than a
/// frame, so a rebuild for some other reason (here a new branch) must reuse the
/// ordered tag rows instead of sorting the same list again.
#[test]
fn a_rebuild_with_the_same_tag_list_reuses_its_sorted_rows() {
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.tags = Loadable::Ready(Arc::new(
        [
            "release-candidate-build-1.9",
            "release-candidate-build-1.10",
        ]
        .map(|name| gitcomet_core::domain::Tag {
            name: name.into(),
            target: CommitId("a".into()),
            created: None,
        })
        .to_vec(),
    ));
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    // The names are long enough to live on the heap, so a reused row shares
    // its name's allocation and a rebuilt one does not.
    let tag_names = |presentation: &SidebarPresentation| {
        presentation
            .rows
            .iter()
            .filter_map(|row| match row {
                BranchSidebarRow::TagItem { name, .. } => Some((name.to_string(), name.as_ptr())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let build = |cache: &mut SidebarPresentationCache, state: &AppState| {
        build_sidebar_presentation(cache, state, &BTreeMap::new(), &BTreeMap::new(), "").unwrap()
    };

    let mut cache = SidebarPresentationCache::default();
    let first = build(&mut cache, &state);
    state.repos[0].branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: "topic".into(),
        target: CommitId("a".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    state.repos[0].branches_rev += 1;
    let second = build(&mut cache, &state);
    assert!(
        !Rc::ptr_eq(&first.rows, &second.rows),
        "the new branch rebuilt the rows"
    );
    assert_eq!(tag_names(&first), tag_names(&second));
    assert_eq!(tag_names(&first)[0].0, "release-candidate-build-1.10");

    // A different list is sorted afresh, even when it reuses the old names.
    state.repos[0].tags = Loadable::Ready(Arc::new(
        [
            "release-candidate-build-1.9",
            "release-candidate-build-1.10",
            "release-candidate-build-2.0",
        ]
        .map(|name| gitcomet_core::domain::Tag {
            name: name.into(),
            target: CommitId("a".into()),
            created: None,
        })
        .to_vec(),
    ));
    state.repos[0].tags_rev += 1;
    let third = build(&mut cache, &state);
    assert_eq!(
        tag_names(&third)
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        [
            "release-candidate-build-2.0",
            "release-candidate-build-1.10",
            "release-candidate-build-1.9"
        ]
    );
}

mod contributed {
    use super::*;
    use crate::view::branch_sidebar::RowHeight;
    use crate::view::sidebar_presentation::ContributedSections;
    use gitcomet_extension_api::{
        BuiltinSection, HostedAction, SidebarLine, SidebarOverrides, SidebarPlacement, SidebarRow,
        SidebarSectionRows, SidebarSpan,
    };

    fn section(id: &str, placement: SidebarPlacement, labels: &[&str]) -> SidebarSectionRows {
        SidebarSectionRows::new(
            format!("section:extension:test/{id}"),
            id.to_owned(),
            labels
                .iter()
                .map(|label| SidebarRow::new(*label, *label, HostedAction::new("Open", |_| {})))
                .collect(),
        )
        .with_placement(placement)
    }

    fn build(
        cache: &mut SidebarPresentationCache,
        state: &AppState,
        collapsed: &BTreeMap<PathBuf, BTreeSet<String>>,
        query: &str,
        scope: Option<&str>,
        revision: u64,
        sections: &[SidebarSectionRows],
    ) -> SidebarPresentation {
        build_with(
            cache,
            state,
            collapsed,
            query,
            scope,
            ContributedSections {
                revision,
                sections,
                replacing: &[],
                overrides: &SidebarOverrides::default(),
            },
        )
    }

    fn build_with(
        cache: &mut SidebarPresentationCache,
        state: &AppState,
        collapsed: &BTreeMap<PathBuf, BTreeSet<String>>,
        query: &str,
        scope: Option<&str>,
        contributed: ContributedSections<'_>,
    ) -> SidebarPresentation {
        build_sidebar_presentation_scoped(
            cache,
            state,
            collapsed,
            &BTreeMap::new(),
            &Default::default(),
            query,
            Default::default(),
            scope,
            Some(contributed),
        )
        .unwrap()
    }

    fn header_ix(presentation: &SidebarPresentation, key: &str) -> usize {
        presentation
            .rows
            .iter()
            .position(|row| {
                crate::view::sidebar_sticky::header_key(row)
                    .is_some_and(|candidate| candidate == key)
            })
            .unwrap_or_else(|| panic!("no header {key}"))
    }

    fn next_section_after(presentation: &SidebarPresentation, ix: usize) -> usize {
        *presentation
            .structure
            .sections
            .iter()
            .find(|section| **section > ix)
            .expect("a later section")
    }

    #[test]
    fn sections_sit_where_they_are_placed_with_a_gap_and_tree_keys() {
        let (state, _) = review_cache_fixture();
        let sections = [
            section(
                "after-local",
                SidebarPlacement::After(BuiltinSection::LocalBranches),
                &["a"],
            ),
            section(
                "before-worktrees",
                SidebarPlacement::Before(BuiltinSection::Worktrees),
                &["b"],
            ),
            section("at-end", SidebarPlacement::End, &["c"]),
            // The fixture has no annex section, so this one goes to the end.
            section(
                "no-annex",
                SidebarPlacement::Before(BuiltinSection::Annex),
                &["d"],
            ),
        ];
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            None,
            1,
            &sections,
        );
        let local = header_ix(&p, branch_sidebar::local_section_storage_key());
        let remote = header_ix(&p, branch_sidebar::remote_section_storage_key());
        let worktrees = header_ix(&p, branch_sidebar::SidebarSection::Worktrees.storage_key());
        let after_local = header_ix(&p, &sections[0].id);
        let before_worktrees = header_ix(&p, &sections[1].id);
        assert_eq!(next_section_after(&p, local), after_local);
        assert_eq!(next_section_after(&p, after_local), remote);
        assert_eq!(next_section_after(&p, before_worktrees), worktrees);
        let last_two = &p.structure.sections[p.structure.sections.len() - 2..];
        assert_eq!(
            last_two,
            [
                header_ix(&p, &sections[2].id),
                header_ix(&p, &sections[3].id)
            ]
        );
        // Worktrees is the first section, so what goes before it opens the list.
        assert_eq!(before_worktrees, 0);
        for section in &sections {
            let header = header_ix(&p, &section.id);
            assert!(header == 0 || matches!(p.rows[header - 1], BranchSidebarRow::SectionSpacer));
            assert!(
                p.row_keys[header + 1].starts_with("tree:"),
                "{}",
                p.row_keys[header + 1]
            );
        }
    }

    #[test]
    fn search_counts_and_keeps_matching_contributed_rows_only() {
        let (state, _) = review_cache_fixture();
        let sections = [section(
            "deploys",
            SidebarPlacement::End,
            &["deploy-preview", "release"],
        )];
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "deploy",
            None,
            1,
            &sections,
        );
        let items: Vec<_> = p
            .rows
            .iter()
            .filter_map(|row| match row {
                BranchSidebarRow::ContributionItem { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(items, ["deploy-preview"]);
        assert_eq!(p.match_count, 1);
        header_ix(&p, &sections[0].id);

        let none = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "nothing-matches-this",
            None,
            1,
            &sections,
        );
        assert!(
            !none
                .rows
                .iter()
                .any(|row| matches!(row, BranchSidebarRow::ContributionHeader { .. }))
        );
    }

    #[test]
    fn search_finds_a_contributed_row_by_its_second_line() {
        let (state, _) = review_cache_fixture();
        let mut sections = [section(
            "agents",
            SidebarPlacement::End,
            &["Fix login", "Docs"],
        )];
        sections[0].rows[0] = sections[0].rows[0].clone().with_detail(
            SidebarLine::new().with(SidebarSpan::text("codex · repo-canvas", Default::default())),
        );
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "codex",
            None,
            1,
            &sections,
        );
        let items: Vec<_> = p
            .rows
            .iter()
            .filter_map(|row| match row {
                BranchSidebarRow::ContributionItem { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(items, ["Fix login"]);
    }

    #[test]
    fn a_section_folds_on_its_fold_key_and_not_on_the_rails_key() {
        let (state, _) = review_cache_fixture();
        let sections = [section("deploys", SidebarPlacement::End, &["one", "two"])];
        let workdir = state.repos[0].spec.workdir.clone();
        let items = |p: &SidebarPresentation| {
            p.rows
                .iter()
                .filter(|row| matches!(row, BranchSidebarRow::ContributionItem { .. }))
                .count()
        };
        // The section's own key is the rail's, and folds nothing here.
        let rail_key = BTreeMap::from([(
            workdir.clone(),
            BTreeSet::from([sections[0].id.to_string()]),
        )]);
        let mut cache = SidebarPresentationCache::default();
        let p = build(&mut cache, &state, &rail_key, "", None, 1, &sections);
        assert!(matches!(
            p.rows[header_ix(&p, &sections[0].id)],
            BranchSidebarRow::ContributionHeader {
                collapsed: false,
                count: Some(2),
                ..
            }
        ));
        assert_eq!(items(&p), 2);

        let folded = BTreeMap::from([(
            workdir,
            BTreeSet::from([branch_sidebar::section_fold_storage_key(&sections[0].id)]),
        )]);
        let mut cache = SidebarPresentationCache::default();
        let p = build(&mut cache, &state, &folded, "", None, 1, &sections);
        let header = header_ix(&p, &sections[0].id);
        assert!(matches!(
            p.rows[header],
            BranchSidebarRow::ContributionHeader {
                collapsed: true,
                count: Some(2),
                ..
            }
        ));
        assert_eq!(header, p.rows.len() - 1, "only the header is left");
        // Search and the rail's flyout still show its rows.
        let p = build(&mut cache, &state, &folded, "two", None, 1, &sections);
        assert_eq!(items(&p), 1);
        let p = build(
            &mut cache,
            &state,
            &folded,
            "",
            Some(&sections[0].id),
            1,
            &sections,
        );
        assert_eq!(items(&p), 2);
        let p = build(&mut cache, &state, &folded, "", None, 1, &sections);
        assert_eq!(items(&p), 0, "and the sidebar has it folded again");
    }

    #[test]
    fn a_contributed_section_hides_by_its_id() {
        let (state, _) = review_cache_fixture();
        let sections = [
            section("deploys", SidebarPlacement::End, &["one", "two"]),
            section("agents", SidebarPlacement::End, &["three"]),
        ];
        let build_hiding = |hidden: &[&str], query: &str| {
            build_sidebar_presentation_scoped(
                &mut SidebarPresentationCache::default(),
                &state,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &hiding(hidden),
                query,
                Default::default(),
                None,
                Some(ContributedSections {
                    revision: 1,
                    sections: &sections,
                    replacing: &[],
                    overrides: &SidebarOverrides::default(),
                }),
            )
            .unwrap()
        };
        let labels = |p: &SidebarPresentation| {
            p.rows
                .iter()
                .filter_map(|row| match row {
                    BranchSidebarRow::ContributionItem { label, .. } => Some(label.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&build_hiding(&[], "")), ["one", "two", "three"]);
        let p = build_hiding(&[sections[0].id.as_ref()], "");
        assert_eq!(labels(&p), ["three"]);
        assert!(!p.structure.headers.contains_key(&sections[0].id));
        assert!(p.structure.headers.contains_key(&sections[1].id));
        assert!(
            labels(&build_hiding(&[sections[0].id.as_ref()], "one")).is_empty(),
            "a search does not look in it"
        );
        // Hidden along with every built-in section, nothing is left to show.
        let mut every: Vec<&str> = sections.iter().map(|section| section.id.as_ref()).collect();
        every.extend([
            branch_sidebar::SidebarSection::Worktrees.storage_key(),
            branch_sidebar::local_section_storage_key(),
            branch_sidebar::remote_section_storage_key(),
            branch_sidebar::submodules_section_storage_key(),
            branch_sidebar::stash_section_storage_key(),
            branch_sidebar::tags_section_storage_key(),
        ]);
        let p = build_hiding(&every, "");
        assert_eq!(*p.rows, [BranchSidebarRow::AllSectionsHidden]);
        // A shown contributed section is a section: no card.
        let p = build_hiding(&every[1..], "");
        assert_eq!(labels(&p), ["one", "two"]);
        assert_eq!(p.rows.len(), 3, "its header and its two rows");
    }

    #[test]
    fn a_rail_section_leaves_out_a_section_placed_after_it() {
        let (state, _) = review_cache_fixture();
        let sections = [section(
            "after-local",
            SidebarPlacement::After(BuiltinSection::LocalBranches),
            &["a"],
        )];
        let rail = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            Some(branch_sidebar::local_section_storage_key()),
            1,
            &sections,
        );
        assert!(!rail.rows.is_empty());
        assert!(rail.rows.iter().all(|row| !matches!(
            row,
            BranchSidebarRow::ContributionHeader { .. } | BranchSidebarRow::ContributionItem { .. }
        )));
    }

    #[test]
    fn a_rail_section_of_a_contributed_section_holds_exactly_its_rows() {
        let (state, _) = review_cache_fixture();
        let sections = [
            section(
                "sessions",
                SidebarPlacement::After(BuiltinSection::LocalBranches),
                &["a", "b"],
            )
            .with_group(
                gitcomet_extension_api::SidebarGroup::new(
                    "stopped",
                    "1 stopped",
                    vec![SidebarRow::new("c", "c", HostedAction::new("Open", |_| {}))],
                )
                .collapsed_by_default(),
            ),
            section("later", SidebarPlacement::End, &["z"]),
        ];
        let rail = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            Some(sections[0].id.as_ref()),
            1,
            &sections,
        );
        let labels: Vec<String> = rail
            .rows
            .iter()
            .map(|row| match row {
                BranchSidebarRow::ContributionItem { label, .. } => label.to_string(),
                BranchSidebarRow::ContributionGroup { label, .. } => format!("[{label}]"),
                other => panic!("a row of another section: {other:?}"),
            })
            .collect();
        assert_eq!(
            labels,
            ["a", "b", "[1 stopped]"],
            "its rows and its folded group, without its header"
        );
    }

    #[test]
    fn a_placed_section_moves_with_the_section_it_is_placed_by() {
        use crate::view::branch_sidebar::SidebarSection;
        use crate::view::branch_sidebar::section_order::{SectionMove, SectionOrder};
        let (state, _) = review_cache_fixture();
        let sections = [section(
            "after-local",
            SidebarPlacement::After(BuiltinSection::LocalBranches),
            &["a"],
        )];
        let mut local_last = SectionOrder::default();
        while local_last.sections().last() != Some(&SidebarSection::Local) {
            local_last = crate::view::panes::hidden_sections::move_section(
                &local_last,
                SidebarSection::Local.storage_key(),
                SectionMove::Down,
                &[],
                &Default::default(),
            );
        }
        let build = |cache: &mut SidebarPresentationCache, order: SectionOrder| {
            build_sidebar_presentation_scoped(
                cache,
                &state,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &SidebarPreferences {
                    section_order: order,
                    ..Default::default()
                },
                "",
                Default::default(),
                None,
                Some(ContributedSections {
                    revision: 1,
                    sections: &sections,
                    replacing: &[],
                    overrides: &SidebarOverrides::default(),
                }),
            )
            .unwrap()
        };
        // One cache serves both orders: a new order rebuilds the tree.
        let mut cache = SidebarPresentationCache::default();
        let p = build(&mut cache, SectionOrder::default());
        let local = header_ix(&p, branch_sidebar::local_section_storage_key());
        assert!(local < header_ix(&p, branch_sidebar::remote_section_storage_key()));
        assert_eq!(
            next_section_after(&p, local),
            header_ix(&p, &sections[0].id)
        );

        let p = build(&mut cache, local_last);
        let local = header_ix(&p, branch_sidebar::local_section_storage_key());
        assert!(local > header_ix(&p, branch_sidebar::tags_section_storage_key()));
        assert_eq!(
            next_section_after(&p, local),
            header_ix(&p, &sections[0].id)
        );
        assert_eq!(
            p.structure.sections.last(),
            Some(&header_ix(&p, &sections[0].id)),
            "Local Branches is last, and its follower after it"
        );
    }

    #[test]
    fn the_rail_lists_sections_in_the_order_the_list_shows_them() {
        use RailSection::{Builtin, Contributed};
        let builtins = [
            BuiltinSection::Worktrees,
            BuiltinSection::LocalBranches,
            BuiltinSection::RemoteBranches,
            BuiltinSection::Stashes,
            BuiltinSection::Tags,
        ];
        let sections = [
            section(
                "before-local",
                SidebarPlacement::Before(BuiltinSection::LocalBranches),
                &["a"],
            ),
            section(
                "after-worktrees",
                SidebarPlacement::After(BuiltinSection::Worktrees),
                &["a"],
            ),
            section("end", SidebarPlacement::End, &["a"]),
            // The repository shows no git-annex section, so this goes last.
            section(
                "after-annex",
                SidebarPlacement::After(BuiltinSection::Annex),
                &["a"],
            ),
            section("empty", SidebarPlacement::End, &[]),
            section(
                "captioned",
                SidebarPlacement::After(BuiltinSection::Tags),
                &[],
            )
            .with_empty_caption("Nothing yet."),
            section("replacement", SidebarPlacement::End, &["a"]),
        ];
        let listed = |replacing: &[(BuiltinSection, usize)], overrides: &SidebarOverrides| {
            rail_sections(
                &builtins,
                ContributedSections {
                    revision: 1,
                    sections: &sections,
                    replacing,
                    overrides,
                },
                &SectionOrder::default(),
            )
        };
        assert_eq!(
            listed(&[], &SidebarOverrides::default()),
            [
                Builtin(BuiltinSection::Worktrees),
                Contributed(0),
                Contributed(1),
                Builtin(BuiltinSection::LocalBranches),
                Builtin(BuiltinSection::RemoteBranches),
                Builtin(BuiltinSection::Stashes),
                Builtin(BuiltinSection::Tags),
                Contributed(2),
                Contributed(3),
                Contributed(5),
                Contributed(6),
            ],
            "a section with nothing to show has no icon"
        );

        // A hidden section leaves the rail, and a replaced one hands its
        // place to the replacement.
        let overrides = SidebarOverrides::new()
            .with_section(
                BuiltinSection::Stashes,
                gitcomet_extension_api::SectionOverride::Hide,
            )
            .with_section(
                BuiltinSection::Tags,
                gitcomet_extension_api::SectionOverride::Replace(Box::new(sections[6].clone())),
            );
        assert_eq!(
            listed(&[(BuiltinSection::Tags, 6)], &overrides),
            [
                Builtin(BuiltinSection::Worktrees),
                Contributed(0),
                Contributed(1),
                Builtin(BuiltinSection::LocalBranches),
                Builtin(BuiltinSection::RemoteBranches),
                Contributed(6),
                Contributed(2),
                Contributed(3),
                Contributed(5),
            ]
        );
    }

    #[test]
    fn a_detail_keeps_a_contributed_row_one_line() {
        let (state, _) = review_cache_fixture();
        let mut sections = [section("deploys", SidebarPlacement::End, &["one", "two"])];
        sections[0].rows[0] = sections[0].rows[0].clone().with_detail(
            SidebarLine::new().with(SidebarSpan::time(std::time::SystemTime::UNIX_EPOCH)),
        );
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            None,
            1,
            &sections,
        );
        let heights: Vec<_> = p
            .rows
            .iter()
            .filter(|row| matches!(row, BranchSidebarRow::ContributionItem { .. }))
            .map(BranchSidebarRow::height)
            .collect();
        assert_eq!(heights, [RowHeight::Line, RowHeight::Line]);
    }

    use gitcomet_extension_api::{
        BranchRowKey, BranchRowOverride, BuiltinRowKey, SectionOverride, SidebarRowOverride,
        SidebarRowPatch,
    };

    /// The review fixture with two tags and the tags section open.
    fn with_tags() -> (AppState, BTreeMap<PathBuf, BTreeSet<String>>) {
        let (mut state, _) = review_cache_fixture();
        state.repos[0].tags = Loadable::Ready(Arc::new(
            ["v1", "v2"]
                .map(|name| gitcomet_core::domain::Tag {
                    name: name.into(),
                    target: CommitId("a".into()),
                    created: None,
                })
                .to_vec(),
        ));
        let open_tags = branch_sidebar::expanded_default_section_storage_key(
            branch_sidebar::tags_section_storage_key(),
        )
        .unwrap();
        let collapsed = BTreeMap::from([(
            state.repos[0].spec.workdir.clone(),
            BTreeSet::from([open_tags]),
        )]);
        (state, collapsed)
    }

    fn changed(
        state: &AppState,
        collapsed: &BTreeMap<PathBuf, BTreeSet<String>>,
        query: &str,
        overrides: &SidebarOverrides,
        sections: &[SidebarSectionRows],
        replacing: &[(BuiltinSection, usize)],
    ) -> SidebarPresentation {
        build_with(
            &mut SidebarPresentationCache::default(),
            state,
            collapsed,
            query,
            None,
            ContributedSections {
                revision: 1,
                sections,
                replacing,
                overrides,
            },
        )
    }

    fn branch_names(p: &SidebarPresentation) -> Vec<String> {
        p.rows
            .iter()
            .filter_map(|row| match row {
                BranchSidebarRow::Branch { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_hidden_branch_is_gone_from_the_tree_search_and_match_count() {
        let (state, collapsed) = with_tags();
        let hide = SidebarOverrides::new().with_branch(
            BranchRowKey::Local("feat/A".into()),
            BranchRowOverride::Hide,
        );
        let p = changed(&state, &collapsed, "", &hide, &[], &[]);
        assert!(!branch_names(&p).iter().any(|name| name.ends_with('A')));
        assert!(branch_names(&p).iter().any(|name| name.ends_with('B')));
        let searched = changed(&state, &collapsed, "feat/", &hide, &[], &[]);
        assert_eq!(searched.match_count, 1);
    }

    #[test]
    fn a_section_an_extension_hides_rows_in_shows_no_count() {
        let (state, collapsed) = with_tags();
        let count = |p: &SidebarPresentation, key: &str| match &p.rows[header_ix(p, key)] {
            BranchSidebarRow::TagsHeader { count, .. }
            | BranchSidebarRow::SectionHeader { count, .. } => *count,
            row => panic!("not a counted header: {row:?}"),
        };
        let tags = branch_sidebar::tags_section_storage_key();
        let local = branch_sidebar::local_section_storage_key();
        let decorated = SidebarOverrides::new().with_branch(
            BranchRowKey::Local("feat/A".into()),
            BranchRowOverride::Decorate(Default::default()),
        );
        let p = changed(&state, &collapsed, "", &decorated, &[], &[]);
        assert_eq!(count(&p, tags), Some(2));
        assert_eq!(count(&p, local), Some(2), "a decoration hides nothing");

        let hide_tag = SidebarOverrides::new()
            .with_row(BuiltinRowKey::Tag("v1".into()), SidebarRowOverride::Hide);
        let p = changed(&state, &collapsed, "", &hide_tag, &[], &[]);
        assert_eq!(count(&p, tags), None, "two tags, one shown: no count");
        assert_eq!(count(&p, local), Some(2), "the other sections keep theirs");

        // Folded, the section has no rows to count either.
        let mut folded_tags = collapsed.clone();
        for keys in folded_tags.values_mut() {
            keys.insert(branch_sidebar::section_fold_storage_key(tags));
        }
        let p = changed(&state, &folded_tags, "", &hide_tag, &[], &[]);
        assert_eq!(count(&p, tags), None);

        let hide_branch = SidebarOverrides::new().with_branch(
            BranchRowKey::Local("feat/A".into()),
            BranchRowOverride::Hide,
        );
        let p = changed(&state, &collapsed, "", &hide_branch, &[], &[]);
        assert_eq!(count(&p, local), None);
        assert_eq!(count(&p, tags), Some(2));
    }

    fn pinned(overrides: &SidebarOverrides) -> SidebarPresentation {
        let (state, pins) = review_cache_fixture();
        build_sidebar_presentation_scoped(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            &pins,
            &Default::default(),
            "",
            Default::default(),
            None,
            Some(ContributedSections {
                revision: 1,
                sections: &[],
                replacing: &[],
                overrides,
            }),
        )
        .unwrap()
    }

    fn has_feat_group(rows: &[BranchSidebarRow]) -> bool {
        rows.iter()
            .any(|row| matches!(row, BranchSidebarRow::GroupHeader { label, .. } if label.as_ref() == "feat/"))
    }

    #[test]
    fn hiding_a_folders_every_branch_drops_the_folder_in_the_tree_and_pins() {
        let shown = pinned(&SidebarOverrides::new());
        assert!(has_feat_group(&shown.pins) && has_feat_group(&shown.rows[shown.pins.len()..]));
        let hide = SidebarOverrides::new()
            .with_branch(
                BranchRowKey::Local("feat/A".into()),
                BranchRowOverride::Hide,
            )
            .with_branch(
                BranchRowKey::Local("feat/B".into()),
                BranchRowOverride::Hide,
            );
        let p = pinned(&hide);
        assert!(!has_feat_group(&p.rows), "{:?}", p.rows);
        assert!(p.pins.is_empty(), "{:?}", p.pins);
    }

    #[test]
    fn hiding_the_local_branches_hides_their_pins() {
        let p = pinned(
            &SidebarOverrides::new()
                .with_section(BuiltinSection::LocalBranches, SectionOverride::Hide),
        );
        assert!(p.pins.is_empty(), "{:?}", p.pins);
        assert!(branch_names(&p).is_empty());
    }

    #[test]
    fn an_empty_replacement_reads_as_hiding_the_section() {
        let (state, collapsed) = with_tags();
        let sections = [section("own-tags", SidebarPlacement::End, &[])];
        let replace = SidebarOverrides::new().with_section(
            BuiltinSection::Tags,
            SectionOverride::Replace(Box::new(sections[0].clone())),
        );
        let p = changed(
            &state,
            &collapsed,
            "",
            &replace,
            &sections,
            &[(BuiltinSection::Tags, 0)],
        );
        assert!(!p.rows.iter().any(|row| matches!(
            row,
            BranchSidebarRow::TagsHeader { .. } | BranchSidebarRow::ContributionHeader { .. }
        )));
    }

    #[test]
    fn a_hidden_section_drops_its_header_and_rows() {
        let (state, collapsed) = with_tags();
        let hide =
            SidebarOverrides::new().with_section(BuiltinSection::Tags, SectionOverride::Hide);
        let p = changed(&state, &collapsed, "", &hide, &[], &[]);
        assert!(!p.rows.iter().any(|row| matches!(
            row,
            BranchSidebarRow::TagsHeader { .. } | BranchSidebarRow::TagItem { .. }
        )));
        assert!(!branch_names(&p).is_empty());
    }

    #[test]
    fn a_replaced_section_sits_in_the_built_in_sections_place() {
        let (state, collapsed) = with_tags();
        let sections = [section("own-tags", SidebarPlacement::End, &["release"])];
        let replace = SidebarOverrides::new().with_section(
            BuiltinSection::Tags,
            SectionOverride::Replace(Box::new(sections[0].clone())),
        );
        let p = changed(
            &state,
            &collapsed,
            "",
            &replace,
            &sections,
            &[(BuiltinSection::Tags, 0)],
        );
        assert!(!p.rows.iter().any(|row| matches!(
            row,
            BranchSidebarRow::TagsHeader { .. } | BranchSidebarRow::TagItem { .. }
        )));
        let plain = changed(&state, &collapsed, "", &SidebarOverrides::new(), &[], &[]);
        let tags_at = header_ix(&plain, branch_sidebar::tags_section_storage_key());
        assert_eq!(header_ix(&p, &sections[0].id), tags_at);
        assert_eq!(
            p.rows
                .iter()
                .filter(|row| matches!(row, BranchSidebarRow::ContributionHeader { .. }))
                .count(),
            1,
            "drawn once, in place, not again at its own placement"
        );
    }

    #[test]
    fn a_detail_from_an_extension_keeps_a_row_one_line() {
        let (state, collapsed) = with_tags();
        let decorate = SidebarOverrides::new()
            .with_row(
                BuiltinRowKey::Tag("v1".into()),
                SidebarRowOverride::Decorate(SidebarRowPatch::new().with_detail(
                    SidebarLine::new().with(SidebarSpan::text("note", Default::default())),
                )),
            )
            .with_row(
                BuiltinRowKey::Tag("v2".into()),
                SidebarRowOverride::Replace(Box::new(
                    SidebarRow::new("own", "own", HostedAction::new("Open", |_| {})).with_detail(
                        SidebarLine::new().with(SidebarSpan::text("note", Default::default())),
                    ),
                )),
            );
        let p = changed(&state, &collapsed, "", &decorate, &[], &[]);
        let heights: Vec<_> = p
            .rows
            .iter()
            .zip(p.heights.iter())
            .filter(|(row, _)| matches!(row, BranchSidebarRow::TagItem { .. }))
            .map(|(_, height)| *height)
            .collect();
        assert_eq!(heights, [RowHeight::Line, RowHeight::Line]);
    }

    fn item_labels(p: &SidebarPresentation) -> Vec<String> {
        p.rows
            .iter()
            .filter_map(|row| match row {
                BranchSidebarRow::ContributionItem { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_group_starts_collapsed_opens_on_its_key_and_under_search() {
        let (state, _) = review_cache_fixture();
        let open_row =
            |label: &str| SidebarRow::new(label, label, HostedAction::new("Open", |_| {}));
        let sections = [
            section("agents", SidebarPlacement::End, &["live-1"]).with_group(
                gitcomet_extension_api::SidebarGroup::new(
                    "stopped",
                    "2 stopped",
                    vec![open_row("old-1"), open_row("old-2")],
                )
                .collapsed_by_default(),
            ),
        ];
        let closed = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            None,
            1,
            &sections,
        );
        assert_eq!(item_labels(&closed), ["live-1"]);
        let group = closed
            .rows
            .iter()
            .position(|row| {
                matches!(
                    row,
                    BranchSidebarRow::ContributionGroup {
                        collapsed: true,
                        ..
                    }
                )
            })
            .expect("the group's line");
        assert!(
            !closed.structure.sections.contains(&group)
                && !matches!(closed.rows[group - 1], BranchSidebarRow::SectionSpacer),
            "a group is not a section"
        );

        let key = format!("group:extension:{}/stopped", sections[0].id);
        let opened = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::from([(state.repos[0].spec.workdir.clone(), BTreeSet::from([key]))]),
            "",
            None,
            1,
            &sections,
        );
        assert_eq!(item_labels(&opened), ["live-1", "old-1", "old-2"]);

        let searched = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "old-2",
            None,
            1,
            &sections,
        );
        assert_eq!(item_labels(&searched), ["old-2"]);
        assert!(
            searched
                .rows
                .iter()
                .any(|row| matches!(row, BranchSidebarRow::ContributionGroup { .. })),
            "the group's line stays over its match"
        );
    }

    #[test]
    fn an_empty_section_shows_its_caption_or_nothing() {
        let (state, _) = review_cache_fixture();
        let quiet = section("quiet", SidebarPlacement::End, &[]);
        let captioned =
            section("agents", SidebarPlacement::End, &[]).with_empty_caption("No sessions today.");
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            None,
            1,
            &[quiet.clone(), captioned.clone()],
        );
        assert!(
            p.rows.iter().all(|row| !matches!(row, BranchSidebarRow::ContributionHeader { collapse_key, .. } if *collapse_key == quiet.id))
        );
        let header = header_ix(&p, &captioned.id);
        assert!(matches!(
            &p.rows[header + 1],
            BranchSidebarRow::ContributionCaption { text, .. } if text.as_ref() == "No sessions today."
        ));
    }

    #[test]
    fn an_empty_caption_keeps_only_the_section_header_with_a_zero_count() {
        let (state, _) = review_cache_fixture();
        let agents = section("agents", SidebarPlacement::End, &[]).with_empty_caption("");
        let p = build(
            &mut SidebarPresentationCache::default(),
            &state,
            &BTreeMap::new(),
            "",
            None,
            1,
            std::slice::from_ref(&agents),
        );
        assert!(matches!(
            &p.rows[header_ix(&p, &agents.id)..],
            [BranchSidebarRow::ContributionHeader { count: Some(0), .. }]
        ));
    }

    #[test]
    fn the_spliced_tree_is_rebuilt_only_when_the_revision_moves() {
        let (state, _) = review_cache_fixture();
        let first = [section("deploys", SidebarPlacement::End, &["one"])];
        let second = [section("deploys", SidebarPlacement::End, &["one", "two"])];
        let mut cache = SidebarPresentationCache::default();
        let a = build(&mut cache, &state, &BTreeMap::new(), "", None, 1, &first);
        let same = build(&mut cache, &state, &BTreeMap::new(), "", None, 1, &first);
        assert!(Rc::ptr_eq(&a.rows, &same.rows));
        let moved = build(&mut cache, &state, &BTreeMap::new(), "", None, 2, &second);
        assert_eq!(moved.rows.len(), a.rows.len() + 1);
    }
}

mod details;
