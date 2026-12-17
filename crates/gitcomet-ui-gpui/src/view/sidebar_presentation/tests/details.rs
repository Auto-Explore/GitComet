use super::*;
use crate::view::branch_sidebar::BranchMenuTarget;
use crate::view::sidebar_details::{DetailAction, DetailLine, DetailsOwner, OpenDetails};
use crate::view::sidebar_sticky::{RowMetrics, RowTops};

const METRICS: RowMetrics = RowMetrics {
    line: 24.0,
    section: 36.0,
    section_gap: 10.0,
    details_line: 20.0,
    details_gap: 6.0,
};

fn build(
    cache: &mut SidebarPresentationCache,
    state: &AppState,
    folds: &BTreeMap<PathBuf, BTreeSet<String>>,
    pins: &BTreeMap<PathBuf, BTreeSet<String>>,
    query: &str,
    open: &OpenDetails,
) -> SidebarPresentation {
    build_sidebar_presentation_with_details(
        cache,
        state,
        folds,
        pins,
        &Arc::default(),
        query,
        TextSearchOptions::default(),
        None,
        None,
        open.input(&state.repos[0]),
    )
    .unwrap()
}

fn position(p: &SidebarPresentation, wanted: impl Fn(&BranchSidebarRow) -> bool) -> usize {
    p.rows.iter().position(wanted).expect("the row is listed")
}

fn is_tag(name: &'static str) -> impl Fn(&BranchSidebarRow) -> bool {
    move |row| matches!(row, BranchSidebarRow::TagItem { name: tag, .. } if tag == name)
}

fn is_stash(index: usize) -> impl Fn(&BranchSidebarRow) -> bool {
    move |row| matches!(row, BranchSidebarRow::StashItem { stash, .. } if stash.index == index)
}

fn details_rows(p: &SidebarPresentation) -> Vec<usize> {
    p.rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, BranchSidebarRow::ItemDetails { .. }))
        .map(|(ix, _)| ix)
        .collect()
}

fn open_row(open: &mut OpenDetails, state: &AppState, p: &SidebarPresentation, ix: usize) {
    let owner = match &p.rows[ix] {
        BranchSidebarRow::WorktreeItem { path, .. } => DetailsOwner::Worktree(path.clone()),
        BranchSidebarRow::TagItem { name, .. } => DetailsOwner::Tag(name.clone()),
        BranchSidebarRow::StashItem { stash, .. } => DetailsOwner::Stash(stash.key.clone()),
        BranchSidebarRow::Branch { target, .. } => DetailsOwner::Branch(target.clone()),
        row => panic!("{row:?} opens no details"),
    };
    open.set(
        &state.repos[0].spec.workdir,
        p.row_keys[ix].clone(),
        owner,
        true,
    );
}

#[test]
fn open_details_follow_their_item_and_move_the_rows_below_by_their_exact_height() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(details_rows(&base).is_empty());
    for ix in [position(&base, is_stash(0)), position(&base, is_tag("v2"))] {
        open_row(&mut open, &state, &base, ix);
    }
    let shown = build(&mut cache, &state, &empty, &empty, "", &open);

    let stash = position(&shown, is_stash(0));
    let tag = position(&shown, is_tag("v2"));
    assert_eq!(details_rows(&shown), [stash + 1, tag + 1]);
    // A stash's ref line, its branch line and its actions; a tag's commit.
    assert_eq!(
        (shown.heights[stash + 1], shown.heights[tag + 1]),
        (
            branch_sidebar::RowHeight::Details { lines: 3 },
            branch_sidebar::RowHeight::Details { lines: 1 }
        )
    );
    assert_eq!(shown.heights.len(), shown.rows.len());
    assert_eq!(shown.row_keys.len(), shown.rows.len());
    assert_eq!(
        shown
            .row_keys
            .iter()
            .filter(|key| !key.starts_with("details:"))
            .collect::<Vec<_>>(),
        base.row_keys.iter().collect::<Vec<_>>(),
        "every other row keeps its key and order"
    );

    // Each row moves down by exactly the details opened above it.
    let (before, after) = (
        RowTops::new(&base.heights, METRICS),
        RowTops::new(&shown.heights, METRICS),
    );
    let stash_details = 3.0 * METRICS.details_line + METRICS.details_gap;
    let tag_details = METRICS.details_line + METRICS.details_gap;
    let mut inserted = 0;
    for (ix, key) in base.row_keys.iter().enumerate() {
        let moved = shown.row_keys.iter().position(|k| k == key).unwrap();
        let shift = match moved {
            moved if moved <= stash => 0.0,
            moved if moved <= tag => stash_details,
            _ => stash_details + tag_details,
        };
        assert_eq!(after.top(moved) - before.top(ix), shift, "{key}");
        inserted = moved - ix;
    }
    assert_eq!(inserted, 2);
    assert_eq!(
        after.total() - before.total(),
        stash_details + tag_details,
        "the scrollbar's content grows by the same"
    );

    // Details are no header: they never stick, and every section still has
    // its blank slot right before it.
    assert!(
        shown
            .structure
            .headers
            .values()
            .all(|ix| !matches!(shown.rows[*ix], BranchSidebarRow::ItemDetails { .. }))
    );
    for section in shown.structure.sections.iter().filter(|ix| **ix > 0) {
        assert!(matches!(
            shown.rows[section - 1],
            BranchSidebarRow::SectionSpacer
        ));
    }
    assert_eq!(
        shown.match_count, base.match_count,
        "details are not search results"
    );
}

#[test]
fn a_folded_section_or_a_search_that_hides_an_item_hides_its_details() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    open_row(&mut open, &state, &base, position(&base, is_tag("v2")));

    // A fold resets the view's cache, as the sidebar does.
    let folds = folded(&state, &[branch_sidebar::tags_section_storage_key()]);
    let mut cache = SidebarPresentationCache::default();
    let shut = build(&mut cache, &state, &folds, &empty, "", &open);
    assert!(
        details_rows(&shut).is_empty(),
        "a folded section hides them"
    );

    let mut cache = SidebarPresentationCache::default();
    let matching = build(&mut cache, &state, &empty, &empty, "v2", &open);
    let tag = position(&matching, is_tag("v2"));
    assert_eq!(
        details_rows(&matching),
        [tag + 1],
        "a matching item keeps them"
    );

    let other = build(&mut cache, &state, &empty, &empty, "v1", &open);
    assert!(
        details_rows(&other).is_empty(),
        "a search that hides the item hides them"
    );

    let again = build(&mut cache, &state, &empty, &empty, "", &open);
    assert_eq!(
        details_rows(&again).len(),
        1,
        "they stay open for when the item shows again"
    );
}

#[test]
fn a_pinned_branch_and_its_copy_in_the_tree_open_on_their_own() {
    let (state, pins) = review_cache_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &pins, "", &open);
    let is_a = |row: &BranchSidebarRow| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "feat/A");
    let pinned = position(&base, is_a);
    let tree = base.rows.iter().rposition(is_a).unwrap();
    assert!(pinned < base.pins.len() && tree >= base.pins.len());

    open_row(&mut open, &state, &base, pinned);
    let shown = build(&mut cache, &state, &empty, &pins, "", &open);
    assert_eq!(
        details_rows(&shown),
        [pinned + 1],
        "only the pinned copy opens"
    );
    assert_eq!(
        shown.pins.len(),
        base.pins.len() + 1,
        "its details sit among the pins"
    );
    assert!(
        shown
            .structure
            .pin_roots
            .iter()
            .all(|ix| !matches!(shown.rows[*ix], BranchSidebarRow::ItemDetails { .. }))
    );

    open_row(&mut open, &state, &base, tree);
    let both = build(&mut cache, &state, &empty, &pins, "", &open);
    assert_eq!(details_rows(&both), [pinned + 1, tree + 2]);
}

#[test]
fn opening_details_in_a_50k_row_list_reuses_its_searched_rows() {
    crate::perf_alloc::in_allocation_test_process(
        concat!(
            module_path!(),
            "::opening_details_in_a_50k_row_list_reuses_its_searched_rows"
        ),
        check_large_list_expansion,
    );
}

fn check_large_list_expansion() {
    let count = 25_000;
    let mut repo = repo_state(RepoId(1), "/tmp/repo");
    repo.head_branch = Loadable::Ready("topic-000000".into());
    repo.branches = Loadable::Ready(Arc::new(
        (0..count)
            .map(|ix| gitcomet_core::domain::Branch {
                name: format!("topic-{ix:06}"),
                target: CommitId("a".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .collect(),
    ));
    repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(
        (0..count)
            .map(|ix| gitcomet_core::domain::RemoteBranch {
                remote: "origin".into(),
                name: format!("topic-{ix:06}"),
                target: CommitId("a".into()),
            })
            .collect(),
    ));
    let state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();

    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(base.rows.len() > 2 * count, "{} rows", base.rows.len());
    let tree = Rc::clone(&cache.projection.as_ref().unwrap().tree);
    let keys = Rc::clone(&cache.projection.as_ref().unwrap().presentation.row_keys);

    let middle = base
        .rows
        .iter()
        .enumerate()
        .skip(base.rows.len() / 2)
        .find(|(_, row)| matches!(row, BranchSidebarRow::Branch { .. }))
        .unwrap()
        .0;
    open_row(&mut open, &state, &base, middle);
    let (shown, stats) = crate::perf_alloc::measure_allocations(|| {
        build(&mut cache, &state, &empty, &empty, "", &open)
    });
    // A few buffers and detail strings, independent of the number of refs.
    assert!(
        stats.alloc_ops < 100,
        "expansion cloned branch names: {stats:?}"
    );
    assert_eq!(details_rows(&shown), [middle + 1]);
    let projection = cache.projection.as_ref().unwrap();
    assert!(
        Rc::ptr_eq(&tree, &projection.tree),
        "opening rebuilt the tree"
    );
    assert!(
        Rc::ptr_eq(&keys, &projection.presentation.row_keys),
        "opening searched and keyed every row again"
    );

    // Folding the last one hands back the plain list as it was.
    open.set(
        &state.repos[0].spec.workdir,
        base.row_keys[middle].clone(),
        DetailsOwner::Branch(BranchMenuTarget::local("x")),
        false,
    );
    let folded = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(Rc::ptr_eq(&folded.rows, &base.rows));
    assert!(
        cache.detailed.is_none(),
        "closing all details releases the extra row list"
    );
}

/// Folding every row moves the open set on to a new revision, so opening
/// another row after it never brings back the first one's cached details.
#[test]
fn folding_all_then_opening_another_row_shows_that_rows_details() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    open_row(&mut open, &state, &base, position(&base, is_tag("v1")));
    let first = build(&mut cache, &state, &empty, &empty, "", &open);
    assert_eq!(details_rows(&first), [position(&first, is_tag("v1")) + 1]);

    open.fold_all();
    let folded = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(details_rows(&folded).is_empty());

    open_row(&mut open, &state, &base, position(&base, is_stash(1)));
    let second = build(&mut cache, &state, &empty, &empty, "", &open);
    assert_eq!(
        details_rows(&second),
        [position(&second, is_stash(1)) + 1],
        "the stash's details, not the tag's"
    );
}

#[test]
fn the_rails_flyout_shows_no_details() {
    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    open_row(&mut open, &state, &base, position(&base, is_tag("v2")));
    assert_eq!(
        details_rows(&build(&mut cache, &state, &empty, &empty, "", &open)).len(),
        1
    );

    let flyout = build_sidebar_presentation_with_details(
        &mut cache,
        &state,
        &empty,
        &empty,
        &Arc::default(),
        "",
        TextSearchOptions::default(),
        Some(branch_sidebar::tags_section_storage_key()),
        None,
        open.input(&state.repos[0]),
    )
    .unwrap();
    position(&flyout, is_tag("v2"));
    assert!(
        details_rows(&flyout).is_empty(),
        "the flyout opened details"
    );
}

fn with_worktree(path: &str) -> AppState {
    let mut state = foldable_fixture();
    let repo = &mut state.repos[0];
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: path.into(),
        head: None,
        branch: Some("feature".into()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    state
}

fn is_worktree(row: &BranchSidebarRow) -> bool {
    matches!(row, BranchSidebarRow::WorktreeItem { .. })
}

fn changes_shown(p: &SidebarPresentation) -> bool {
    let ix = position(p, is_worktree);
    matches!(&p.rows[ix + 1], BranchSidebarRow::ItemDetails { lines } if lines.contains(&DetailLine::Changes))
}

#[test]
fn replacing_an_open_item_hides_its_native_details_until_it_returns() {
    use gitcomet_extension_api::{HostedAction, SidebarLineRow};

    let state = foldable_fixture();
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    let branch = position(&base, |row| {
        matches!(row,
            BranchSidebarRow::Branch { target: BranchMenuTarget::Local { name }, .. } if name == "feat/A"
        )
    });
    for ix in [
        branch,
        position(&base, is_tag("v2")),
        position(&base, is_stash(0)),
    ] {
        open_row(&mut open, &state, &base, ix);
    }

    let action = HostedAction::new("Show review", |_| {});
    let replacements = SidebarOverrides::new()
        .with_branch(
            BranchRowKey::Local("feat/A".into()),
            BranchRowOverride::Replace(Box::new(SidebarLineRow::new(
                "branch",
                "Review",
                action.clone(),
            ))),
        )
        .with_row(
            BuiltinRowKey::Tag("v2".into()),
            SidebarRowOverride::Replace(Box::new(SidebarRow::new("tag", "Review", action))),
        );
    let unchanged = SidebarOverrides::new().with_row(
        BuiltinRowKey::Tag("v2".into()),
        SidebarRowOverride::Decorate(gitcomet_extension_api::SidebarRowPatch::new()),
    );
    for (revision, overrides, count) in [
        (1, &unchanged, 3),
        (2, &replacements, 1),
        (3, &unchanged, 3),
    ] {
        let shown = build_sidebar_presentation_with_details(
            &mut cache,
            &state,
            &empty,
            &empty,
            &Arc::default(),
            "",
            TextSearchOptions::default(),
            None,
            Some(ContributedSections {
                revision,
                sections: &[],
                replacing: &[],
                overrides,
            }),
            open.input(&state.repos[0]),
        )
        .unwrap();
        assert_eq!(details_rows(&shown).len(), count);
        assert!(matches!(
            shown.rows[position(&shown, is_stash(0)) + 1],
            BranchSidebarRow::ItemDetails { .. }
        ));
    }
}

#[test]
fn filtering_worktrees_tracks_a_checkout_in_another_tab() {
    let mut state = with_worktree("/tmp/linked");
    let mut linked = repo_state(RepoId(2), "/tmp/linked");
    linked.head_branch = Loadable::Ready("feat/A".into());
    state.repos.push(linked);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let open = OpenDetails::default();
    let mut matches = |state: &AppState, query: &str| {
        build(&mut cache, state, &empty, &empty, query, &open)
            .rows
            .iter()
            .any(is_worktree)
    };
    assert!(!matches(&state, "feature"));
    assert!(matches(&state, "feat/A"));
    state.repos[1].head_branch = Loadable::Ready("feat/B".into());
    assert!(!matches(&state, "feat/A"));
    assert!(matches(&state, "feat/B"));
    state.repos[1].head_branch = Loadable::Ready("HEAD".into());
    assert!(!matches(&state, "feat/B"));
    assert!(!matches(&state, "feature"));
    assert!(matches(&state, "linked"));
}

#[test]
fn branch_actions_follow_the_live_checkout_in_another_tab() {
    let mut state = with_worktree("/tmp/linked");
    let mut linked = repo_state(RepoId(2), "/tmp/linked");
    linked.head_branch = Loadable::Ready("feat/A".into());
    state.repos.push(linked);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    let ix = position(
        &base,
        |row| matches!(row, BranchSidebarRow::Branch { name, .. } if name == "feat/A"),
    );
    open_row(&mut open, &state, &base, ix);
    for (head, expected) in [
        ("feat/A", DetailAction::OpenWorktree("/tmp/linked".into())),
        ("HEAD", DetailAction::Checkout("feat/A".into())),
        ("feat/A", DetailAction::OpenWorktree("/tmp/linked".into())),
    ] {
        state.repos[1].head_branch = Loadable::Ready(head.into());
        let shown = build(&mut cache, &state, &empty, &empty, "", &open);
        assert!(shown.worktree_badges.listed_path("feature").is_none());
        assert_eq!(
            shown.worktree_badges.listed_path("feat/A").is_some(),
            head == "feat/A"
        );
        let BranchSidebarRow::ItemDetails { lines } = &shown.rows[ix + 1] else {
            panic!("branch details should stay open");
        };
        assert_eq!(lines.last(), Some(&DetailLine::Actions(vec![expected])));
    }
}

#[test]
fn open_worktree_details_follow_a_linked_tab_detaching_and_switching_back() {
    let mut state = with_worktree("/tmp/feature");
    let mut linked = RepoState::new_opening(
        RepoId(9001),
        gitcomet_core::domain::RepoSpec {
            workdir: "/tmp/feature".into(),
        },
    );
    linked.head_branch = Loadable::Ready("feat/A".into());
    state.repos.push(linked);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    let ix = position(&base, is_worktree);
    open_row(&mut open, &state, &base, ix);
    let mut shows_upstream = |state: &AppState| {
        let shown = build(&mut cache, state, &empty, &empty, "", &open);
        let BranchSidebarRow::ItemDetails { lines } = &shown.rows[ix + 1] else {
            panic!("the worktree lost its open details");
        };
        lines
            .iter()
            .any(|line| matches!(line, DetailLine::Upstream(_)))
    };
    assert!(shows_upstream(&state));
    let linked = state.repos.last_mut().unwrap();
    linked.head_branch = Loadable::Ready("HEAD".into());
    linked.detached_head_commit = Some(CommitId("1234".into()));
    assert!(!shows_upstream(&state));
    let linked = state.repos.last_mut().unwrap();
    linked.head_branch = Loadable::Ready("feat/A".into());
    linked.detached_head_commit = None;
    assert!(shows_upstream(&state));
}

#[test]
fn open_worktree_details_follow_a_missing_and_restored_folder() {
    let path = PathBuf::from("/tmp/feature");
    let mut state = with_worktree("/tmp/feature");
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    let ix = position(&base, is_worktree);
    open_row(&mut open, &state, &base, ix);
    for missing in [false, true, false] {
        let repo = &mut state.repos[0];
        let Loadable::Ready(trees) = &mut repo.worktrees else {
            unreachable!()
        };
        Arc::make_mut(trees)[0].missing = missing;
        repo.worktrees_rev += 1;
        repo.branch_sidebar_rev += 1;
        let shown = build(&mut cache, &state, &empty, &empty, "", &open);
        let BranchSidebarRow::ItemDetails { lines } = &shown.rows[ix + 1] else {
            panic!("the worktree lost its open details");
        };
        assert_eq!(lines.contains(&DetailLine::MissingFolder), missing);
        let action = if missing {
            DetailAction::RemoveWorktree {
                path: path.clone(),
                branch: Some("feature".to_owned()),
            }
        } else {
            DetailAction::OpenInNewTab(path.clone())
        };
        assert_eq!(lines.last(), Some(&DetailLine::Actions(vec![action])));
    }
}

#[test]
fn a_status_refresh_that_keeps_an_open_worktree_dirty_reuses_the_rows() {
    let mut state = with_worktree("/tmp/feature");
    let dirty = |modified: usize| {
        Loadable::Ready(Arc::new(vec![
            gitcomet_core::domain::WorktreeDirtySummary {
                path: "/tmp/feature".into(),
                modified,
                ..Default::default()
            },
        ]))
    };
    state.repos[0].worktree_dirty = dirty(2);
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    let ix = position(&base, is_worktree);
    open_row(&mut open, &state, &base, ix);
    let shown = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(changes_shown(&shown));

    state.repos[0].worktree_dirty = dirty(5);
    state.repos[0].worktree_dirty_rev += 1;
    let refreshed = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(Rc::ptr_eq(&refreshed.rows, &shown.rows));
    assert!(Rc::ptr_eq(&refreshed.heights, &shown.heights));
    assert!(Rc::ptr_eq(&refreshed.structure, &shown.structure));

    state.repos[0].worktree_dirty = dirty(0);
    state.repos[0].worktree_dirty_rev += 1;
    let clean = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(!changes_shown(&clean));
    let branch_sidebar::RowHeight::Details { lines } = shown.heights[ix + 1] else {
        panic!("no worktree details");
    };
    assert_eq!(
        clean.heights[ix + 1],
        branch_sidebar::RowHeight::Details { lines: lines - 1 }
    );
}

#[test]
fn only_a_listed_worktrees_changes_can_resize_its_details() {
    use gitcomet_core::domain::{FileStatus, FileStatusKind};
    let mut state = with_worktree("/tmp/repo");
    let empty = BTreeMap::new();
    let mut cache = SidebarPresentationCache::default();
    let mut open = OpenDetails::default();
    let base = build(&mut cache, &state, &empty, &empty, "", &open);
    open_row(&mut open, &state, &base, position(&base, is_worktree));
    open_row(&mut open, &state, &base, position(&base, is_tag("v2")));
    let shown = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(!changes_shown(&shown));
    let matching = build(&mut cache, &state, &empty, &empty, "v2", &open);
    assert_eq!(details_rows(&matching).len(), 1);
    assert!(!matching.rows.iter().any(is_worktree));

    let staged = Arc::new(vec![FileStatus {
        path: "added".into(),
        kind: FileStatusKind::Added,
        conflict: None,
    }]);
    state.repos[0].staged_status = Loadable::Ready(staged);
    state.repos[0].staged_status_rev += 1;
    let refreshed = build(&mut cache, &state, &empty, &empty, "v2", &open);
    assert!(Rc::ptr_eq(&matching.rows, &refreshed.rows));

    let dirty = build(&mut cache, &state, &empty, &empty, "", &open);
    assert!(changes_shown(&dirty));
    state.repos[0].staged_status = Loadable::Ready(Arc::default());
    state.repos[0].staged_status_rev += 1;
    let clean = build(&mut cache, &state, &empty, &empty, "", &open);
    assert_eq!(clean.heights, shown.heights);
    assert!(!changes_shown(&clean));
}
