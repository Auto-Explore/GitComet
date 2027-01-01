//! Hosted file lists over in-memory files: caller-defined groups, mark
//! glyphs and visible-path chips.

use super::*;
use crate::view::hosted::file_list::{FileListView, HostedFileList};
use gitcomet_core::domain::{CommitFileChange, FileStatusKind, LineStats};
use gitcomet_extension_api::panes::FileListImpl;
use gitcomet_extension_api::{
    FileListFilterChip, FileListGroups, FileListMarks, FileListMode, FileListVisible, Registry,
    RepositoryHandle, RowGlyph, RowMark,
};
use std::collections::{BTreeMap, BTreeSet};

struct ListHolder(gpui::AnyView);

impl Render for ListHolder {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// A hosted list of `paths`, all modified, in a window of its own.
fn mount_list(
    cx: &mut gpui::TestAppContext,
    paths: impl IntoIterator<Item = String>,
) -> (
    HostedFileList,
    gpui::Entity<FileListView>,
    &mut gpui::VisualTestContext,
) {
    let changes = paths
        .into_iter()
        .map(|path| CommitFileChange::new(PathBuf::from(path), FileStatusKind::Modified))
        .collect();
    let (list, entity, _shell, cx) = mount_changes(cx, changes, None);
    (list, entity, cx)
}

/// A hosted list of `changes` in a window of its own, beside the shell that
/// shows its menus. With `defaults` it starts from them, as the user's;
/// without, in the tree layout and path order.
fn mount_changes(
    cx: &mut gpui::TestAppContext,
    changes: Vec<CommitFileChange>,
    defaults: Option<crate::view::FileListDefaults>,
) -> (
    HostedFileList,
    gpui::Entity<FileListView>,
    gpui::WindowHandle<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    cx.update(|app| {
        let registry = Registry::build(vec![Box::new(
            gitcomet_extension_example::review::ReviewExtension,
        )])
        .unwrap();
        crate::view::extension_host::install(registry, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (shell, shell_cx) = GitCometView::open_test_window(cx, store, events);
    let host = shell_cx.update(|_, app| shell.read(app).extension_window.as_ref().unwrap().host());
    let workdir = PathBuf::from("/tmp/hosted-file-lists");
    let lifetime = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: workdir.clone(),
        },
    )
    .lifetime();
    let repository = RepositoryHandle::new(host.id(), RepoId(1), lifetime, workdir);
    let files = Arc::new(changes);
    let shell_window = shell_cx
        .window_handle()
        .downcast::<GitCometView>()
        .expect("the shell window");
    let entity = shell_cx.update(|_, app| {
        app.new(|cx| match defaults {
            Some(defaults) => {
                gitcomet_ui_kit::globals::set(cx, defaults);
                FileListView::snapshot(host, repository, files, cx)
            }
            None => FileListView::benchmark_snapshot(host, repository, files, cx),
        })
    });
    let view: gpui::AnyView = entity.clone().into();
    let (_holder, cx) = cx.add_window_view(move |_, _| ListHolder(view));
    let list = HostedFileList {
        entity: entity.clone(),
    };
    draw(cx);
    (list, entity, shell_window, cx)
}

fn edited(path: &str, text: &str) -> CommitFileChange {
    let mut edit = gitcomet_core::edit_signature::EditSignatureBuilder::default();
    edit.added(text.as_bytes());
    CommitFileChange::new(PathBuf::from(path), FileStatusKind::Modified).with_line_stats(
        LineStats {
            additions: Some(1),
            deletions: Some(0),
            edit: edit.finish(),
        },
    )
}

/// The shell window, drawn, for the menus a hosted list opens there.
fn shell_window(
    cx: &mut gpui::VisualTestContext,
    shell: gpui::WindowHandle<GitCometView>,
) -> gpui::VisualTestContext {
    let mut shell_cx = gpui::VisualTestContext::from_window(shell.into(), cx);
    draw(&mut shell_cx);
    shell_cx
}

fn shell_popover(
    cx: &mut gpui::VisualTestContext,
    shell: gpui::WindowHandle<GitCometView>,
) -> Option<PopoverKind> {
    cx.update(|_, app| {
        shell
            .read(app)
            .expect("the shell window")
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    })
}

/// The user's defaults decide the layout and sort a hosted list opens with;
/// its layout icon then steps through the layouts in its own shape.
#[gpui::test]
fn a_hosted_list_starts_from_the_defaults_and_steps_its_layout(cx: &mut gpui::TestAppContext) {
    let defaults = crate::view::FileListDefaults {
        layout: crate::view::FileListLayout::Groups,
        sort: crate::view::rows::CommitFileSort::Edits,
    };
    let changes = vec![
        edited("a.rs", "x"),
        edited("b.rs", "y"),
        edited("c.rs", "x"),
    ];
    let (list, entity, _shell, cx) = mount_changes(cx, changes, Some(defaults));
    let id = list_id(cx, &entity);
    let icon = |key: &str| selector(format!("hosted_file_list_{id}_layout_button_{key}"));

    assert_eq!(shown(cx, &list), vec!["a.rs", "c.rs", "b.rs"], "Edits");
    assert!(cx.debug_bounds(icon("groups")).is_some());
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_group_Modified")))
            .is_some(),
        "grouped by kind"
    );

    click_debug_selector(cx, icon("groups"));
    draw(cx);
    assert!(
        cx.debug_bounds(icon("flat")).is_some(),
        "Groups → Flat list"
    );
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_group_Modified")))
            .is_none()
    );
    click_debug_selector(cx, icon("flat"));
    draw(cx);
    assert!(cx.debug_bounds(icon("tree")).is_some(), "Flat list → Tree");
    assert_eq!(
        shown(cx, &list),
        vec!["a.rs", "c.rs", "b.rs"],
        "the layout leaves the sort alone"
    );
}

/// The sort button and a right click on the layout icon open their menus
/// through the host, and an entry applies to this list.
#[gpui::test]
fn a_hosted_lists_menus_choose_its_sort_and_layout(cx: &mut gpui::TestAppContext) {
    let changes = vec![
        edited("a.rs", "x"),
        edited("b.rs", "y"),
        edited("c.rs", "x"),
    ];
    let (list, entity, shell, cx) = mount_changes(cx, changes, None);
    let id = list_id(cx, &entity);
    assert_eq!(shown(cx, &list), vec!["a.rs", "b.rs", "c.rs"]);

    click_debug_selector(cx, selector(format!("hosted_file_list_{id}_sort")));
    cx.run_until_parked();
    assert!(matches!(
        shell_popover(cx, shell),
        Some(PopoverKind::Hosted { menu: true, .. })
    ));
    let mut shell_cx = shell_window(cx, shell);
    assert!(
        shell_cx
            .debug_bounds("context_menu_entry_icon_Path: Ascending")
            .is_some(),
        "the current sort is checked"
    );
    click_debug_selector(&mut shell_cx, "context_menu_edits_repeated_first");
    draw(cx);
    assert_eq!(shown(cx, &list), vec!["a.rs", "c.rs", "b.rs"]);

    let layout = selector(format!("hosted_file_list_{id}_layout_button_tree"));
    let center = cx.debug_bounds(layout).expect("the layout icon").center();
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds(layout).is_some(),
        "a right click opens the menu without stepping"
    );
    let mut shell_cx = shell_window(cx, shell);
    click_debug_selector(&mut shell_cx, "context_menu_groups");
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!(
            "hosted_file_list_{id}_layout_button_groups"
        )))
        .is_some()
    );
}

fn draw(cx: &mut gpui::VisualTestContext) {
    for _ in 0..2 {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
    }
}

fn list_id(cx: &mut gpui::VisualTestContext, entity: &gpui::Entity<FileListView>) -> u64 {
    cx.update(|_, app| entity.read(app).test_parts().0)
}

fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn shown(cx: &mut gpui::VisualTestContext, list: &HostedFileList) -> Vec<String> {
    cx.update(|_, app| {
        list.files(app)
            .into_iter()
            .map(|file| file.path.to_string_lossy().into_owned())
            .collect()
    })
}

/// A flat list lines its paths' ellipses up as the status lists do, through
/// one alignment group its visible rows report to; a tree's leaf names do not.
#[gpui::test]
fn flat_rows_align_their_path_ellipses(cx: &mut gpui::TestAppContext) {
    let long = |leaf: &str| {
        format!(
            "crates/a-directory-name-long-enough/to-overflow/any-sidebar-width/{}/{leaf}",
            "nested/".repeat(60)
        )
    };
    let flat = crate::view::FileListDefaults {
        layout: crate::view::FileListLayout::Flat,
        sort: crate::view::rows::CommitFileSort::default(),
    };
    let changes = ["a.rs", "much_longer_name.rs"]
        .map(|leaf| CommitFileChange::new(PathBuf::from(long(leaf)), FileStatusKind::Modified))
        .to_vec();
    let (_list, entity, _shell, cx) = mount_changes(cx, changes, Some(flat));
    draw(cx);
    let (aligned, painted) = cx.update(|_, app| {
        let list = entity.read(app);
        (
            list.path_alignment_for_test(),
            list.painted_path_ellipses_for_test(),
        )
    });
    assert!(aligned.visible_signature.is_some(), "{aligned:?}");
    let anchor = aligned.anchor.expect("both rows are truncated");
    // A frame carries nothing over, so its rows align among themselves.
    assert_eq!(painted.len(), 2, "{painted:?}");
    assert!(
        painted.iter().all(|x| *x <= anchor) && painted[0] == painted[1],
        "anchor {anchor:?}, painted {painted:?}"
    );
}

/// A list's first marks show at whatever revision they carry, zero too: a
/// revision tells a publication from the one before it, and the first has
/// none.
#[gpui::test]
fn the_first_marks_show_at_revision_zero(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["a.rs", "b.rs"].map(String::from));
    let id = list_id(cx, &entity);
    let flagged = RowMark::new(gpui::red())
        .with_glyph(RowGlyph::Text("F".into()))
        .with_label("flagged");
    cx.update(|_, app| {
        list.set_marks(
            FileListMarks::new(0, BTreeMap::from([(PathBuf::from("a.rs"), flagged)])),
            app,
        )
    });
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_glyph_a.rs")))
            .is_some(),
        "a.rs draws its glyph"
    );
}

/// A glyph takes a column before the file icon in every row once any mark
/// has one; a label alone adds no column.
#[gpui::test]
fn mark_glyphs_draw_in_their_own_column(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["a.rs", "b.rs"].map(String::from));
    let id = list_id(cx, &entity);
    let glyph = |path: &str| selector(format!("hosted_file_list_{id}_glyph_{path}"));
    let marks = |revision, mark: RowMark| {
        FileListMarks::new(revision, BTreeMap::from([(PathBuf::from("a.rs"), mark)]))
    };
    cx.update(|_, app| list.set_marks(marks(1, RowMark::new(gpui::red()).with_label("note")), app));
    draw(cx);
    assert!(cx.debug_bounds(glyph("a.rs")).is_none());

    let flagged = RowMark::new(gpui::red())
        .with_glyph(RowGlyph::Text("F".into()))
        .with_label("flagged");
    cx.update(|_, app| list.set_marks(marks(1, flagged), app));
    draw(cx);
    let a = cx
        .debug_bounds(glyph("a.rs"))
        .expect("a.rs draws its glyph");
    let row_a = cx
        .debug_bounds(selector(format!("hosted_file_list_{id}_file_a.rs")))
        .unwrap();
    assert!(
        a.origin.x - row_a.origin.x < row_a.size.width / 4.0,
        "the glyph leads the row"
    );
    assert!(
        cx.debug_bounds(glyph("b.rs")).is_none(),
        "an empty slot only"
    );
}

/// A trailing mark draws after the row's line counts, on its own row only.
#[gpui::test]
fn trailing_marks_follow_the_line_counts(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["a.rs", "b.rs"].map(String::from));
    let id = list_id(cx, &entity);
    let trailing = |path: &str| selector(format!("hosted_file_list_{id}_trailing_{path}"));
    let comments = RowMark::new(gpui::blue())
        .with_glyph(RowGlyph::Text("C".into()))
        .with_label("3");
    let initial = FileListMarks::new(1, BTreeMap::new());
    cx.update(|_, app| list.set_marks(initial.clone(), app));
    draw(cx);
    cx.update(|_, app| {
        list.set_marks(
            initial.with_trailing(BTreeMap::from([(PathBuf::from("a.rs"), comments)])),
            app,
        )
    });
    draw(cx);
    let mark = cx
        .debug_bounds(trailing("a.rs"))
        .expect("a.rs draws its trailing mark");
    let row = cx
        .debug_bounds(selector(format!("hosted_file_list_{id}_file_a.rs")))
        .unwrap();
    assert!(
        mark.origin.x - row.origin.x > row.size.width / 2.0,
        "it trails the row"
    );
    assert!(cx.debug_bounds(trailing("b.rs")).is_none());
}

/// A Visible chip shows only its paths and clears on a second click; a
/// replacement of the same label applies while it is active.
#[gpui::test]
fn visible_chips_filter_and_follow_their_replacements(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["a.rs", "b.rs", "c.rs"].map(String::from));
    let id = list_id(cx, &entity);
    let chip = |revision, paths: &[&str]| {
        FileListFilterChip::visible(
            "Flagged",
            FileListVisible::new(
                revision,
                paths.iter().map(PathBuf::from).collect::<BTreeSet<_>>(),
            ),
        )
    };
    cx.update(|_, app| list.set_filter_chips(vec![chip(1, &["a.rs"])], app));
    draw(cx);
    assert_eq!(shown(cx, &list), vec!["a.rs", "b.rs", "c.rs"]);

    let flagged = selector(format!("file_filter_{id}_0"));
    click_debug_selector(cx, flagged);
    draw(cx);
    assert_eq!(shown(cx, &list), vec!["a.rs"]);

    cx.update(|_, app| list.set_filter_chips(vec![chip(2, &["a.rs", "c.rs"])], app));
    draw(cx);
    assert_eq!(
        shown(cx, &list),
        vec!["a.rs", "c.rs"],
        "the active chip follows"
    );

    click_debug_selector(cx, flagged);
    draw(cx);
    assert_eq!(shown(cx, &list), vec!["a.rs", "b.rs", "c.rs"]);

    // The extension can set the same filter directly.
    cx.update(|_, app| {
        let visible = FileListVisible::new(3, BTreeSet::from([PathBuf::from("b.rs")]));
        list.set_visible(Some(visible), app)
    });
    assert_eq!(shown(cx, &list), vec!["b.rs"]);
}

#[gpui::test]
fn pinned_group_header_covers_the_file_on_hover_and_press(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::{painted_control_quads, solid_color};

    let (list, entity, cx) = mount_list(cx, (0..100).map(|n| format!("{n:02}.rs")));
    cx.update(|_, app| list.set_mode(FileListMode::Grouped, app));
    draw(cx);
    let (id, scroll, _) = cx.update(|_, app| entity.read(app).test_parts());
    scroll.scroll_to_item_strict(1, gpui::ScrollStrategy::Top);
    draw(cx);

    let sticky = selector(format!("hosted_file_list_{id}_sticky_Modified"));
    let file = selector(format!("hosted_file_list_{id}_file_00.rs"));
    let center = cx.debug_bounds(sticky).unwrap().center();
    assert!(cx.debug_bounds(file).unwrap().contains(&center));
    let header_fill = |cx: &mut gpui::VisualTestContext| {
        draw(cx);
        let fill = painted_control_quads(cx, sticky)
            .iter()
            .rev()
            .find_map(|(background, _)| solid_color(background))
            .expect("pinned header background");
        assert_eq!(fill.alpha, 1.0, "the header must hide the file beneath it");
        fill
    };

    let resting = header_fill(cx);
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    let hovered = header_fill(cx);
    assert_ne!(hovered, resting);
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_ne!(header_fill(cx), hovered);
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(cx);
    assert!(cx.debug_bounds(file).is_none());
    assert!(cx.update(|_, app| list.selected(app)).is_none());
}

/// Custom groups over 100k files: scrolling reads the grouped rows it has,
/// and only a new grouping revision regroups.
#[gpui::test]
fn scrolling_a_grouped_100k_list_never_regroups(cx: &mut gpui::TestAppContext) {
    let paths = (0..100_000).map(|n| format!("src/group_{}/file_{n}.rs", n / 100));
    let (list, entity, cx) = mount_list(cx, paths);
    let id = list_id(cx, &entity);
    let groups = |revision| {
        FileListGroups::new(
            revision,
            vec!["Even".into(), "Odd".into()],
            |path: &Path| Some(path.as_os_str().len() % 2),
        )
    };
    cx.update(|_, app| {
        list.set_mode(FileListMode::Grouped, app);
        list.set_groups(Some(groups(1)), app);
    });
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_group_Even")))
            .is_some()
    );
    let builds = cx.update(|_, app| entity.read(app).test_group_builds());
    let scroll = cx.update(|_, app| entity.read(app).test_parts().1);
    for item in [50_000, 99_000, 10, 70_000] {
        scroll.scroll_to_item(item, gpui::ScrollStrategy::Top);
        draw(cx);
    }
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_sticky_Odd")))
            .is_some(),
        "the Odd group is pinned while its files scroll"
    );
    assert_eq!(
        cx.update(|_, app| entity.read(app).test_group_builds()),
        builds,
        "scrolling never regroups"
    );

    cx.update(|_, app| list.set_groups(Some(groups(2)), app));
    draw(cx);
    let (buckets, _) = cx.update(|_, app| entity.read(app).test_group_builds());
    assert_eq!(buckets, builds.0 + 1, "a new revision regroups once");
}

#[gpui::test]
fn programmatic_selection_reveals_and_scrolls_a_folded_file(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, (0..200).map(|n| format!("dir_{n:03}/file.rs")));
    let id = list_id(cx, &entity);
    cx.update(|_, app| {
        entity.update(app, |view, _| {
            view.test_collapse_directory(PathBuf::from("dir_190"));
        });
    });
    draw(cx);
    cx.update(|_, app| assert!(list.select_path(Path::new("dir_190/file.rs"), app)));
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!(
            "hosted_file_list_{id}_file_dir_190/file.rs"
        )))
        .is_some()
    );
    cx.update(|_, app| {
        list.set_mode(FileListMode::Grouped, app);
        entity.update(app, |view, _| view.test_collapse_group(2));
        assert!(list.select_path(Path::new("dir_190/file.rs"), app));
    });
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!(
            "hosted_file_list_{id}_file_dir_190/file.rs"
        )))
        .is_some()
    );
    cx.update(|_, app| {
        list.set_filter("another-file".into(), Default::default(), app);
        assert!(!list.select_path(Path::new("dir_190/file.rs"), app));
    });
}

#[gpui::test]
fn file_rows_open_the_native_context_menu(cx: &mut gpui::TestAppContext) {
    let (list, entity, shell, cx) = mount_changes(
        cx,
        vec![
            CommitFileChange::new(PathBuf::from("a.rs"), FileStatusKind::Renamed)
                .with_old_path(Some("before.rs".into())),
        ],
        None,
    );
    let id = list_id(cx, &entity);
    let row = selector(format!("hosted_file_list_{id}_file_a.rs"));
    let center = cx.debug_bounds(row).unwrap().center();
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(
        matches!(shell_popover(cx, shell), Some(PopoverKind::ChangeFileMenu { target, kind: FileStatusKind::Renamed, .. }) if target.file_path() == Some(Path::new("a.rs")) && target.old_file_path() == Some(Path::new("before.rs")))
    );
    assert!(
        cx.update(|_, app| list.selected(app)).is_none(),
        "opening a menu does not change the diff selection"
    );
}

/// The filter's options change how its query matches: case-insensitive
/// substring by default, then match case, whole word and regex; a query
/// that is not a valid regex shows nothing.
#[gpui::test]
fn filter_options_set_how_the_query_matches(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::text_search::TextSearchOptions;
    let (list, _entity, cx) = mount_list(
        cx,
        ["src/Main.rs", "src/main_test.rs", "docs/domain.md"].map(String::from),
    );
    let filter = |cx: &mut gpui::VisualTestContext, query: &str, options: TextSearchOptions| {
        cx.update(|_, app| {
            list.set_filter(query.into(), options, app);
        });
        shown(cx, &list)
    };
    assert_eq!(
        filter(cx, "main", TextSearchOptions::default()),
        ["docs/domain.md", "src/Main.rs", "src/main_test.rs"]
    );
    let match_case = TextSearchOptions {
        match_case: true,
        ..Default::default()
    };
    assert_eq!(filter(cx, "Main", match_case), ["src/Main.rs"]);
    let whole_word = TextSearchOptions {
        whole_word: true,
        ..Default::default()
    };
    assert_eq!(filter(cx, "main", whole_word), ["src/Main.rs"]);
    let regex = TextSearchOptions {
        regex: true,
        ..Default::default()
    };
    assert_eq!(filter(cx, r"\.md$", regex), ["docs/domain.md"]);
    assert!(filter(cx, "(", regex).is_empty());
}

/// A query chip matches its text as written, whatever options the filter
/// it replaces had: `C++` is not read as a regex.
#[gpui::test]
fn a_query_chip_matches_its_text_as_written(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::text_search::TextSearchOptions;
    let (list, entity, cx) = mount_list(cx, ["src/C++/a.cc", "src/CC/b.cc"].map(String::from));
    let id = list_id(cx, &entity);
    cx.update(|_, app| {
        list.set_filter_chips(vec![FileListFilterChip::query("C++", "c++")], app);
        let regex = TextSearchOptions {
            regex: true,
            ..Default::default()
        };
        list.set_filter("b".into(), regex, app);
    });
    draw(cx);
    assert_eq!(shown(cx, &list), ["src/CC/b.cc"]);
    click_debug_selector(cx, selector(format!("file_filter_{id}_0")));
    draw(cx);
    assert_eq!(shown(cx, &list), ["src/C++/a.cc"]);
}

fn switch_commit(cx: &mut gpui::VisualTestContext, list: &HostedFileList, id: &str) {
    cx.update(|_, app| {
        list.set_source(
            gitcomet_extension_api::ChangeSource::Commit(CommitId(id.into())),
            app,
        );
        assert!(list.is_loading(app));
    });
    draw(cx);
}

#[gpui::test]
fn commit_switches_keep_only_inactive_rows_for_at_most_100_ms(cx: &mut gpui::TestAppContext) {
    let (list, entity, shell, cx) = mount_changes(cx, vec![edited("a.rs", "a")], None);
    let id = list_id(cx, &entity);
    let row = selector(format!("hosted_file_list_{id}_file_a.rs"));
    let status = selector(format!("hosted_file_list_{id}_status"));
    cx.update(|_, app| assert!(list.select_path(Path::new("a.rs"), app)));
    switch_commit(cx, &list, "second");
    let center = cx.debug_bounds(row).unwrap().center();
    assert!(cx.debug_bounds(status).is_none());
    assert!(shown(cx, &list).is_empty());
    cx.simulate_click(center, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    assert!(shell_popover(cx, shell).is_none());
    cx.update(|_, app| {
        assert!(list.selected(app).is_none());
        assert!(!list.select_path(Path::new("a.rs"), app));
        entity.update(app, |view, cx| {
            assert!(view.streamed_revision().is_none());
            assert!(view.streamed_files().is_empty());
            view.follow_streamed_file(Path::new("a.rs"), cx);
        });
        assert!(list.selected(app).is_none());
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(70));
    switch_commit(cx, &list, "third");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(29));
    draw(cx);
    assert!(cx.debug_bounds(row).is_some());
    assert!(cx.debug_bounds(status).is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    draw(cx);
    assert!(cx.debug_bounds(row).is_none());
    assert!(cx.debug_bounds(status).is_some());
    assert!(cx.update(|_, app| list.is_loading(app)));
}

#[gpui::test]
fn fresh_rows_cancel_the_commit_switch_timer(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["old.rs".into()]);
    let id = list_id(cx, &entity);
    switch_commit(cx, &list, "second");
    cx.update(|_, app| {
        entity.update(app, |view, cx| {
            view.apply_files(
                Loadable::Ready(Arc::new(vec![edited("new.rs", "b")])),
                3,
                false,
                cx,
            );
        })
    });
    draw(cx);
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_file_old.rs")))
            .is_none()
    );
    assert!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_file_new.rs")))
            .is_some()
    );
    assert_eq!(shown(cx, &list), ["new.rs"]);
    assert!(!cx.update(|_, app| list.is_loading(app)));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    draw(cx);
    assert_eq!(shown(cx, &list), ["new.rs"]);
    cx.update(|_, app| assert!(list.select_path(Path::new("new.rs"), app)));
}

#[gpui::test]
fn filtered_and_empty_commits_do_not_flash_progress_or_delay_errors(cx: &mut gpui::TestAppContext) {
    let (list, entity, cx) = mount_list(cx, ["old.rs".into()]);
    cx.update(|_, app| list.set_filter("missing".into(), Default::default(), app));
    switch_commit(cx, &list, "empty");
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("No changes"));
    cx.update(|_, app| {
        entity.update(app, |view, cx| {
            view.apply_files(Loadable::Ready(Arc::default()), 3, false, cx)
        });
        assert!(!list.is_loading(app));
        list.set_filter("".into(), Default::default(), app);
    });
    draw(cx);
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("No changes"));
    assert!(shown(cx, &list).is_empty());
    switch_commit(cx, &list, "bad");
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("No changes"));
    cx.update(|_, app| {
        entity.update(app, |view, cx| {
            view.apply_files(Loadable::Error("unavailable".into()), 5, false, cx)
        });
        assert!(!list.is_loading(app));
        assert_eq!(entity.read(app).load_error(), Some("unavailable"));
    });
    draw(cx);
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("unavailable"));
}

/// The status the list drew in place of rows, if it drew one.
fn drawn_status(
    cx: &mut gpui::VisualTestContext,
    entity: &gpui::Entity<FileListView>,
) -> Option<String> {
    let id = list_id(cx, entity);
    let status = cx.update(|_, app| entity.read(app).status_for_test());
    assert_eq!(
        cx.debug_bounds(selector(format!("hosted_file_list_{id}_status")))
            .is_some(),
        status.is_some()
    );
    status.map(|status| status.to_string())
}

#[gpui::test]
fn a_commit_switch_keeps_the_progress_text_of_a_commit_still_loading(
    cx: &mut gpui::TestAppContext,
) {
    let (list, entity, cx) = mount_list(cx, ["old.rs".into()]);
    switch_commit(cx, &list, "second");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    draw(cx);
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("Loading…"));
    switch_commit(cx, &list, "third");
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("Loading…"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    draw(cx);
    assert_eq!(drawn_status(cx, &entity).as_deref(), Some("Loading…"));
}

#[gpui::test]
fn a_switched_commits_rows_start_at_the_top(cx: &mut gpui::TestAppContext) {
    let files = |commit: &str| {
        (0..400)
            .map(|ix| edited(&format!("{commit}{ix:03}.rs"), "a"))
            .collect::<Vec<_>>()
    };
    let (list, entity, _shell, cx) = mount_changes(cx, files("first"), None);
    let scroll = cx.update(|_, app| entity.read(app).test_parts().1);
    let offset = |scroll: &gpui::UniformListScrollHandle| scroll.0.borrow().base_handle.offset().y;
    scroll.scroll_to_item(300, gpui::ScrollStrategy::Top);
    cx.update(|_, app| entity.update(app, |_, cx| cx.notify()));
    draw(cx);
    assert!(offset(&scroll) < gpui::px(-1.0));
    switch_commit(cx, &list, "second");
    cx.update(|_, app| {
        entity.update(app, |view, cx| {
            view.apply_files(Loadable::Ready(Arc::new(files("second"))), 3, false, cx)
        })
    });
    draw(cx);
    assert_eq!(
        shown(cx, &list).first().map(String::as_str),
        Some("second000.rs")
    );
    assert!(offset(&scroll) > gpui::px(-1.0));
}

#[gpui::test]
fn a_press_on_one_commit_cannot_pick_the_next_commits_row(cx: &mut gpui::TestAppContext) {
    let (list, entity, shell, cx) = mount_changes(cx, vec![edited("old.rs", "a")], None);
    let id = list_id(cx, &entity);
    let center = cx
        .debug_bounds(selector(format!("hosted_file_list_{id}_file_old.rs")))
        .unwrap()
        .center();
    for (button, commit) in [
        (gpui::MouseButton::Left, "two"),
        (gpui::MouseButton::Right, "three"),
    ] {
        cx.simulate_mouse_down(center, button, gpui::Modifiers::default());
        switch_commit(cx, &list, commit);
        cx.update(|_, app| {
            entity.update(app, |view, cx| {
                view.apply_files(
                    Loadable::Ready(Arc::new(vec![edited("new.rs", commit)])),
                    3,
                    false,
                    cx,
                )
            });
        });
        draw(cx);
        cx.simulate_mouse_up(center, button, gpui::Modifiers::default());
        draw(cx);
        assert!(cx.update(|_, app| list.selected(app)).is_none());
        assert!(shell_popover(cx, shell).is_none());
    }
}
