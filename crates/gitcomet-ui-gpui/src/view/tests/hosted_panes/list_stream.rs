//! A hosted pane that follows a hosted file list as one stream of its files.

use super::*;
use crate::view::DiffContentMode;
use crate::view::hosted::diff_pane::DiffPaneView;
use crate::view::hosted::file_list::FileListView;
use crate::view::panes::diff::stream::DiffStreamView;
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_extension_api::{
    DiffAnnotation, DiffAnnotations, DiffFile, DiffFileDecor, DiffFileDecorProvider,
    DiffHostedView, DiffInset, DiffLineRange, DiffPaneEvent, DiffScrollAnchor, FileList,
    FileListFilterChip, FileListGroups, FileListMode, FileListSort, FileListVisible,
};
use gitcomet_state::diff_session::{DiffStreamMsg, DiffViewId, StreamOwner};
use gitcomet_state::model::DiffSelectionMode;
use gitcomet_ui_kit::test_support::VisualTestContext;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const FILES: [&str; 5] = [
    "docs/guide.txt",
    "src/a.rs",
    "src/b.rs",
    "tests/c.rs",
    "z.rs",
];
const LINES: usize = 300;
const EDITED_LINE: usize = 150;

fn unstaged(path: &str) -> DiffTarget {
    DiffTarget::working_tree(path.into(), DiffArea::Unstaged)
}

fn repository_of_five_edited_files() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    for path in FILES {
        if let Some(parent) = Path::new(path).parent() {
            std::fs::create_dir_all(root.join(parent)).unwrap();
        }
        std::fs::write(root.join(path), numbered(path, LINES, None)).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    for path in FILES {
        std::fs::write(root.join(path), numbered(path, LINES, Some(EDITED_LINE))).unwrap();
    }
    dir
}

struct Followed<'a> {
    _dir: tempfile::TempDir,
    holder: gpui::Entity<PaneHolder>,
    store: AppStore,
    view: gpui::Entity<GitCometView>,
    /// The window that draws the menus a hosted pane opens.
    shell: gpui::AnyWindowHandle,
    cx: &'a mut VisualTestContext,
    pane: DiffPane,
    list: FileList,
    events: Rc<RefCell<Vec<DiffPaneEvent>>>,
    picks: Rc<Cell<usize>>,
}

fn follow_the_list(cx: &mut gpui::TestAppContext, policy: DiffPanePolicy) -> Followed<'_> {
    follow_the_list_decorated(cx, policy, None)
}

/// [`follow_the_list`], the pane decorating each file with what
/// `file_decor` gives.
fn follow_the_list_decorated(
    cx: &mut gpui::TestAppContext,
    policy: DiffPanePolicy,
    file_decor: Option<DiffFileDecorProvider>,
) -> Followed<'_> {
    follow_with_options(
        cx,
        DiffPaneOptions {
            policy,
            file_decor,
            ..Default::default()
        },
    )
}

fn follow_with_options(cx: &mut gpui::TestAppContext, options: DiffPaneOptions) -> Followed<'_> {
    let (dir, store, view, app_cx) =
        open_repository_in(cx, Arc::new(TestBackend), repository_of_five_edited_files());
    app_cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_content_mode(DiffContentMode::Full, cx);
            view.set_diff_word_wrap(false, cx);
        })
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let picks = Rc::new(Cell::new(0));
    let (seen, picked) = (events.clone(), picks.clone());
    let (pane, list) = app_cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        let list = host
            .create_file_list(
                &repository,
                ChangeSource::worktree(DiffArea::Unstaged, false),
                move |_, _, _| picked.set(picked.get() + 1),
                app,
            )
            .unwrap();
        list.set_mode(FileListMode::Flat, app);
        list.set_sort(FileListSort::PathAscending, app);
        let pane = host
            .create_diff_pane(
                &repository,
                unstaged(FILES[0]),
                DiffPaneOptions {
                    on_event: Some(Rc::new(move |event, _| seen.borrow_mut().push(event))),
                    ..options
                },
                app,
            )
            .unwrap();
        pane.set_file_list(Some(&list), app);
        (pane, list)
    });
    store.dispatch(DiffStreamMsg::SetMode {
        mode: DiffSelectionMode::Stream,
    });
    let shown = pane.view();
    let shell = app_cx.update(|window, _| window.window_handle());
    let (holder, cx) = cx.open_view(move |_, _| PaneHolder(shown));
    let mut followed = Followed {
        holder,
        shell,
        _dir: dir,
        store,
        view,
        cx,
        pane,
        list,
        events,
        picks,
    };
    followed.settle("the stream of the list's files", |followed| {
        followed.streamed() == FILES.map(PathBuf::from) && !followed.pane_is_loading()
    });
    followed
}

impl Followed<'_> {
    fn settle(&mut self, what: &str, mut ready: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.draw();
            if ready(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn draw(&mut self) {
        let (state, view) = (self.store.snapshot(), self.view.clone());
        self.cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.ui_model
                    .update(cx, |model, cx| model.set_state(state, cx))
            });
        });
        for _ in 0..3 {
            self.cx.update(|window, app| {
                let _ = window.draw(app);
            });
            self.cx.run_until_parked();
        }
    }

    fn pane_entity(&self) -> gpui::Entity<DiffPaneView> {
        self.pane
            .view()
            .downcast::<DiffPaneView>()
            .unwrap_or_else(|_| panic!("a hosted diff pane"))
    }

    fn list_entity(&self) -> gpui::Entity<FileListView> {
        self.list
            .view()
            .downcast::<FileListView>()
            .unwrap_or_else(|_| panic!("a hosted file list"))
    }

    fn stream(&mut self) -> gpui::Entity<DiffStreamView> {
        let pane = self.pane_entity();
        self.cx
            .update(|_, app| pane.read(app).stream_for_test())
            .expect("the pane follows a list")
    }

    fn streamed(&mut self) -> Vec<PathBuf> {
        let stream = self.stream();
        self.cx.update(|_, app| stream.read(app).section_keys())
    }

    fn listed(&mut self) -> Vec<PathBuf> {
        let list = self.list.clone();
        self.cx.update(|_, app| list.ordered_paths(app))
    }

    fn pane_is_loading(&mut self) -> bool {
        let pane = self.pane.clone();
        self.cx.update(|_, app| pane.is_loading(app))
    }

    fn target(&mut self) -> Option<DiffTarget> {
        let pane = self.pane.clone();
        self.cx.update(|_, app| pane.target(app))
    }

    fn top_of(&mut self, path: &str) -> gpui::Pixels {
        let ix = self
            .streamed()
            .iter()
            .position(|key| key == Path::new(path))
            .expect("a streamed file");
        let stream = self.stream();
        self.cx.update(|_, app| stream.read(app).section_tops()[ix])
    }

    fn scroll_top(&mut self) -> gpui::Pixels {
        let stream = self.stream();
        self.cx.update(|_, app| stream.read(app).scroll_top())
    }

    fn scroll_into(&mut self, path: &str) {
        let stream = self.stream();
        // Estimated heights can clamp the scroll to an earlier file. Wait
        // for the live sections only, as the scroll itself loads distant files.
        self.settle("the live sections' rows", |followed| {
            followed.cx.update(|_, app| {
                stream
                    .read(app)
                    .loaded_renderers()
                    .iter()
                    .all(|renderer| renderer.read(app).stream_file_loaded())
            })
        });
        let top = self.top_of(path) + px(1.0);
        self.cx
            .update(|_, app| stream.update(app, |stream, cx| stream.scroll_to(top, cx)));
        let viewed = unstaged(path);
        self.settle("the scrolled-to file to be the viewed one", |followed| {
            followed.target().as_ref() == Some(&viewed)
        });
    }

    fn files_viewed(&self) -> Vec<DiffTarget> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DiffPaneEvent::FileViewed(target) => Some(target.clone()),
                _ => None,
            })
            .collect()
    }

    fn targets_echoed(&self) -> Vec<Option<DiffTarget>> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DiffPaneEvent::TargetChanged(target) => Some(target.clone()),
                _ => None,
            })
            .collect()
    }

    fn sessions(&self) -> Vec<(DiffViewId, DiffTarget, Option<StreamOwner>)> {
        self.store.snapshot().repos[0]
            .diff_sessions
            .iter()
            .map(|(view, session)| (*view, session.target.clone(), session.stream_owner()))
            .collect()
    }

    fn own_session(&mut self) -> DiffViewId {
        let pane = self.pane_entity();
        DiffViewId(self.cx.update(|_, app| pane.read(app).view_id()))
    }
}

#[gpui::test]
fn a_hosted_stream_stacks_the_files_in_the_order_its_list_shows_them(
    cx: &mut gpui::TestAppContext,
) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let list = followed.list.clone();
    let list_entity = followed.list_entity();
    let paths = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    let expect = |followed: &mut Followed, what: &str, expected: Vec<PathBuf>| {
        followed.settle(what, |followed| followed.streamed() == expected);
        assert_eq!(
            followed.listed(),
            expected,
            "{what}: as the list orders them"
        );
    };

    followed
        .cx
        .update(|_, app| list.set_sort(FileListSort::PathDescending, app));
    let mut descending = paths(&FILES);
    descending.reverse();
    expect(&mut followed, "the descending sort", descending);

    followed.cx.update(|_, app| {
        list.set_sort(FileListSort::PathAscending, app);
        list.set_mode(FileListMode::Tree, app);
    });
    let tree = followed.listed();
    expect(&mut followed, "the tree layout", tree.clone());
    followed.cx.update(|_, app| {
        list_entity.update(app, |list, cx| {
            list.test_collapse_directory("src".into());
            cx.notify();
        })
    });
    expect(&mut followed, "a collapsed directory", tree);

    followed.cx.update(|_, app| {
        list.set_mode(FileListMode::Grouped, app);
        list.set_groups(
            Some(FileListGroups::new(
                1,
                vec!["Rust".into(), "Text".into()],
                |path: &Path| match path.extension()?.to_str()? {
                    "rs" => Some(0),
                    _ => Some(1),
                },
            )),
            app,
        );
    });
    let grouped = paths(&[FILES[1], FILES[2], FILES[3], FILES[4], FILES[0]]);
    expect(&mut followed, "the custom groups", grouped.clone());
    followed.cx.update(|_, app| {
        list_entity.update(app, |list, cx| {
            list.test_collapse_group(0);
            cx.notify();
        })
    });
    expect(&mut followed, "a collapsed group", grouped);

    followed
        .cx
        .update(|_, app| list.set_filter("src", Default::default(), app));
    expect(&mut followed, "the filter", paths(&[FILES[1], FILES[2]]));

    followed.cx.update(|_, app| {
        list.set_filter("", Default::default(), app);
        let chosen: std::collections::BTreeSet<PathBuf> = [FILES[4], FILES[0]]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        list.set_filter_chips(
            vec![FileListFilterChip::visible(
                "Chosen",
                FileListVisible::new(1, chosen),
            )],
            app,
        );
        assert!(!list.filter_chip_active("Chosen", app));
        list_entity.update(app, |list, cx| {
            list.test_apply_chip(0);
            cx.notify();
        });
        assert!(list.filter_chip_active("Chosen", app));
        assert!(!list.filter_chip_active("Unknown", app));
    });
    expect(
        &mut followed,
        "the filter chip",
        paths(&[FILES[4], FILES[0]]),
    );
    followed.cx.update(|_, app| {
        list.set_filter_chips(
            vec![FileListFilterChip::visible(
                "Chosen",
                FileListVisible::new(
                    2,
                    std::collections::BTreeSet::from([PathBuf::from(FILES[1])]),
                ),
            )],
            app,
        );
        assert!(list.filter_chip_active("Chosen", app));
        list.set_visible(None, app);
        assert!(!list.filter_chip_active("Chosen", app));
    });
}

#[gpui::test]
fn a_stream_header_button_acts_on_its_file_without_scrolling(cx: &mut gpui::TestAppContext) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let mut followed = follow_with_options(cx, header_buttons(&clicked, None));
    let (regular, pinned) = stream_button_bounds(&mut followed);
    let top = followed.scroll_top();
    let viewed = followed.target();
    for (button, path) in [(regular, FILES[2]), (pinned, FILES[1])] {
        followed
            .cx
            .simulate_click(button.center(), Default::default());
        followed.draw();
        assert_eq!(clicked.borrow_mut().pop(), Some(unstaged(path)));
        assert_eq!(followed.scroll_top(), top);
        assert_eq!(followed.target(), viewed);
        assert_eq!(followed.picks.get(), 0);
    }
}

/// Every heading holds one button between the host's controls. Only the
/// regular heading gets the optional label.
fn header_buttons(
    clicked: &Rc<RefCell<Vec<DiffTarget>>>,
    label: Option<gpui::SharedString>,
) -> DiffPaneOptions {
    use gitcomet_extension_api::{DiffHeaderButton, DiffHeaderItem, HostedAction};
    let record = clicked.clone();
    DiffPaneOptions {
        stream_header: Some(Rc::new(move |target, _| {
            let record = record.clone();
            let label = label.as_ref().filter(|_| *target == unstaged(FILES[2]));
            let target = target.clone();
            let button = DiffHeaderButton::new(
                "check",
                "icons/check.svg",
                HostedAction::new("Check file", move |_| {
                    record.borrow_mut().push(target.clone())
                }),
            );
            vec![
                DiffHeaderItem::ViewControls,
                DiffHeaderItem::Button(if let Some(label) = label {
                    button.with_label(label.clone())
                } else {
                    button
                }),
                DiffHeaderItem::StageToggle,
            ]
        })),
        ..Default::default()
    }
}

/// A heading's items as `list` names them: "view", "stage", or a button's
/// id, which `clicked` records when the button runs. A button named for a
/// style takes it, and the one named "disabled" is disabled.
fn header_list(
    clicked: &Rc<RefCell<Vec<&'static str>>>,
    list: impl Fn() -> Vec<&'static str> + 'static,
) -> DiffPaneOptions {
    use gitcomet_extension_api::{
        DiffHeaderButton, DiffHeaderButtonStyle, DiffHeaderItem, HostedAction,
    };
    let record = clicked.clone();
    DiffPaneOptions {
        stream_header: Some(Rc::new(move |_, _| {
            list()
                .into_iter()
                .map(|name| match name {
                    "view" => DiffHeaderItem::ViewControls,
                    "stage" => DiffHeaderItem::StageToggle,
                    id => {
                        let record = record.clone();
                        let run = HostedAction::new(id, move |_| record.borrow_mut().push(id));
                        let button =
                            DiffHeaderButton::new(id, "icons/check.svg", run).with_label(id);
                        DiffHeaderItem::Button(match id {
                            "accent" => button.with_style(DiffHeaderButtonStyle::Accent),
                            "selected" => button.with_style(DiffHeaderButtonStyle::Selected),
                            "danger" => button.with_style(DiffHeaderButtonStyle::Danger),
                            "disabled" => button.disabled_reason(Some("Nothing to check")),
                            _ => button,
                        })
                    }
                })
                .collect()
        })),
        ..Default::default()
    }
}

/// Show the third file's heading below the pinned second file's.
fn show_a_regular_heading_under_a_pinned_one(followed: &mut Followed) {
    followed.scroll_into(FILES[1]);
    let stream = followed.stream();
    let top = followed.top_of(FILES[2]) - px(180.);
    followed
        .cx
        .update(|_, app| stream.update(app, |s, cx| s.scroll_to(top, cx)));
    followed.draw();
}

/// The regular heading's button's bounds, then the pinned heading's.
fn stream_button_bounds(
    followed: &mut Followed,
) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
    show_a_regular_heading_under_a_pinned_one(followed);
    let bounds =
        |followed: &mut Followed, selector| followed.cx.debug_bounds(selector).expect(selector);
    (
        bounds(followed, "diff_stream_section_action_2_check"),
        bounds(followed, "diff_stream_pinned_action_1_check"),
    )
}

#[gpui::test]
fn a_stream_heading_draws_its_items_in_the_order_its_owner_lists(cx: &mut gpui::TestAppContext) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let options = header_list(&clicked, || vec!["first", "stage", "second", "view"]);
    let mut followed = follow_with_options(cx, options);
    show_a_regular_heading_under_a_pinned_one(&mut followed);

    for selectors in [
        [
            "diff_stream_section_action_2_first",
            "diff_stream_section_stage_2",
            "diff_stream_section_action_2_second",
            "diff_stream_section_inline_2",
        ],
        [
            "diff_stream_pinned_action_1_first",
            "diff_stream_pinned_stage_1",
            "diff_stream_pinned_action_1_second",
            "diff_stream_pinned_inline_1",
        ],
    ] {
        let drawn = selectors.map(|selector| {
            followed
                .cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector}"))
        });
        assert!(
            drawn.is_sorted_by_key(|bounds| bounds.left()),
            "{selectors:?}: {drawn:?}"
        );
        for (button, id) in [(drawn[0], "first"), (drawn[2], "second")] {
            followed
                .cx
                .simulate_click(button.center(), Default::default());
            followed.draw();
            assert_eq!(clicked.borrow_mut().drain(..).collect::<Vec<_>>(), [id]);
        }
    }
}

#[gpui::test]
fn a_stream_heading_leaves_out_the_host_controls_its_owner_does_not_list(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let listed = Rc::new(Cell::new(true));
    let host_controls = listed.clone();
    let options = header_list(&clicked, move || {
        if host_controls.get() {
            vec!["view", "only", "stage"]
        } else {
            vec!["only"]
        }
    });
    let mut followed = follow_with_options(cx, options);
    let host_parts = [
        "diff_stream_section_inline_0",
        "diff_stream_section_stage_0",
    ];
    for part in host_parts {
        assert!(followed.cx.debug_bounds(part).is_some(), "{part}");
    }

    listed.set(false);
    followed.draw();
    for part in host_parts {
        assert!(followed.cx.debug_bounds(part).is_none(), "{part}");
    }
    assert!(
        followed
            .cx
            .debug_bounds("diff_stream_section_action_0_only")
            .is_some()
    );
}

/// Opens the first file's menu from its pinned heading's path and gives
/// the menu's entries.
fn open_file_menu(followed: &mut Followed) -> Vec<String> {
    let path = followed
        .cx
        .debug_bounds("diff_stream_pinned_path_0")
        .expect("the first file opens at its change, under its pinned heading");
    followed
        .cx
        .simulate_click(path.center(), gpui::Modifiers::default());
    followed.draw();
    followed.cx.update(|_, app| {
        let host = followed.view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.open_menu_labels_for_test(cx))
    })
}

fn close_file_menu(followed: &mut Followed) {
    followed.cx.update(|_, app| {
        let host = followed.view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });
    followed.draw();
}

/// Clicks an entry of the open menu, in the window that draws it.
fn click_menu_entry(followed: &mut Followed, selector: &'static str) {
    let mut shell = VisualTestContext::from_window(followed.shell, followed.cx);
    shell.update(|window, app| {
        let _ = window.draw(app);
    });
    click_debug_selector(&mut shell, selector);
    followed.draw();
}

#[gpui::test]
fn the_file_menu_holds_the_view_choices_of_a_heading_without_view_controls(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let listed = Rc::new(Cell::new(true));
    let view_controls = listed.clone();
    let options = header_list(&clicked, move || {
        if view_controls.get() {
            vec!["view", "stage"]
        } else {
            vec!["stage"]
        }
    });
    let mut followed = follow_with_options(cx, options);
    let with_view_controls = open_file_menu(&mut followed);
    assert!(
        with_view_controls
            .iter()
            .any(|label| label == "Copy absolute path")
            && !with_view_controls.iter().any(|label| label == "Collapsed"),
        "{with_view_controls:?}"
    );
    close_file_menu(&mut followed);

    listed.set(false);
    followed.draw();
    let without = open_file_menu(&mut followed);
    assert!(
        without.iter().any(|label| label == "Copy absolute path")
            && without.iter().any(|label| label == "Collapsed"),
        "{without:?}"
    );
    click_menu_entry(&mut followed, "context_menu_collapsed");
    let stream = followed.stream();
    followed.cx.update(|_, app| {
        let renderer = stream
            .read(app)
            .file_renderer(&unstaged(FILES[0]))
            .unwrap()
            .read(app);
        assert_eq!(renderer.diff_content_mode, DiffContentMode::Collapsed);
    });
}

#[gpui::test]
fn the_file_menu_stages_the_file_of_a_heading_without_stage_where_the_policy_allows(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let listed = Rc::new(Cell::new(true));
    let stage = listed.clone();
    let options = header_list(&clicked, move || {
        if stage.get() {
            vec!["view", "stage"]
        } else {
            vec!["view"]
        }
    });
    let mut followed = follow_with_options(cx, options);
    let offers_stage = |followed: &mut Followed| {
        let labels = open_file_menu(followed);
        assert!(
            labels.iter().any(|label| label == "Copy absolute path"),
            "{labels:?}"
        );
        labels.iter().any(|label| label == "Stage")
    };
    assert!(!offers_stage(&mut followed), "the heading holds Stage");
    close_file_menu(&mut followed);

    listed.set(false);
    let pane = followed.pane.clone();
    followed
        .cx
        .update(|_, app| pane.set_policy(DiffPanePolicy::read_only(), app));
    followed.draw();
    assert!(!offers_stage(&mut followed), "the policy forbids staging");
    close_file_menu(&mut followed);

    followed
        .cx
        .update(|_, app| pane.set_policy(DiffPanePolicy::default(), app));
    followed.draw();
    assert!(
        followed
            .cx
            .debug_bounds("diff_stream_pinned_stage_0")
            .is_none()
    );
    assert!(offers_stage(&mut followed));
    click_menu_entry(&mut followed, "context_menu_stage");
    let root = followed._dir.path().to_path_buf();
    followed.settle("the first file staged", |_| {
        crate::test_support::git(&root, &["diff", "--cached", "--name-only"])
            == format!("{}\n", FILES[0]).into_bytes()
    });
}

#[gpui::test]
fn a_header_button_keeps_its_label_in_less_room_without_the_host_controls(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let listed = Rc::new(Cell::new(false));
    let host_controls = listed.clone();
    let options = header_list(&clicked, move || {
        if host_controls.get() {
            vec!["view", "labelled", "stage"]
        } else {
            vec!["labelled"]
        }
    });
    let mut followed = follow_with_options(cx, options);
    let button = |followed: &mut Followed| {
        followed.draw();
        followed
            .cx
            .debug_bounds("diff_stream_section_action_0_labelled")
            .unwrap()
    };
    let labelled = button(&mut followed).size.width;
    let height = followed
        .cx
        .update(|window, _| window.viewport_size().height);
    let between_the_two_turning_points = labelled + px(280.);
    followed
        .cx
        .simulate_resize(gpui::size(between_the_two_turning_points, height));
    assert_eq!(button(&mut followed).size.width, labelled);

    listed.set(true);
    assert!(button(&mut followed).size.width < labelled);
}

/// The visible fill a control paints under its content.
fn painted_ground(followed: &mut Followed, selector: &'static str) -> Option<gpui::Rgba> {
    crate::test_support::painted_control_quads(followed.cx, selector)
        .into_iter()
        .filter_map(|(fill, _)| crate::kit::test_support::solid_color(&fill))
        .find(|fill| fill.a > 0.0)
}

fn narrow_the_window(followed: &mut Followed) {
    let height = followed
        .cx
        .update(|window, _| window.viewport_size().height);
    followed.cx.simulate_resize(gpui::size(px(300.), height));
    followed.draw();
}

#[gpui::test]
fn a_header_button_draws_the_ground_of_its_style_with_and_without_its_label(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let options = header_list(&clicked, || vec!["plain", "accent", "selected", "danger"]);
    let mut followed = follow_with_options(cx, options);
    let grounds = |followed: &mut Followed| {
        [
            "diff_stream_pinned_action_0_plain",
            "diff_stream_pinned_action_0_accent",
            "diff_stream_pinned_action_0_selected",
            "diff_stream_pinned_action_0_danger",
        ]
        .map(|selector| painted_ground(followed, selector))
    };
    let width = |followed: &mut Followed| {
        let button = "diff_stream_pinned_action_0_selected";
        followed.cx.debug_bounds(button).expect(button).size.width
    };

    let labelled = width(&mut followed);
    let [plain, accent, selected, danger] = grounds(&mut followed);
    assert_eq!([plain, accent], [None, None]);
    assert!(
        selected.is_some() && danger.is_some() && selected != danger,
        "selected {selected:?}, danger {danger:?}"
    );

    narrow_the_window(&mut followed);
    assert!(width(&mut followed) < labelled, "the icon alone");
    assert_eq!(grounds(&mut followed), [plain, accent, selected, danger]);
}

#[gpui::test]
fn a_disabled_header_button_does_not_run_its_action(cx: &mut gpui::TestAppContext) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let options = header_list(&clicked, || vec!["disabled", "plain"]);
    let mut followed = follow_with_options(cx, options);
    for (button, ran) in [
        ("diff_stream_pinned_action_0_disabled", vec![]),
        ("diff_stream_pinned_action_0_plain", vec!["plain"]),
    ] {
        let bounds = followed.cx.debug_bounds(button).expect(button);
        followed
            .cx
            .simulate_click(bounds.center(), Default::default());
        followed.draw();
        assert_eq!(*clicked.borrow(), ran, "{button}");
    }
}

#[gpui::test]
fn an_icon_only_header_button_takes_the_room_of_the_headings_own_icons(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let options = header_list(&clicked, || vec!["plain", "danger"]);
    let mut followed = follow_with_options(cx, options);
    narrow_the_window(&mut followed);
    let mut size = |selector| followed.cx.debug_bounds(selector).expect(selector).size;
    let copy_path = size("diff_stream_pinned_copy_0");
    assert_eq!(size("diff_stream_pinned_action_0_plain"), copy_path);
    assert_eq!(size("diff_stream_pinned_action_0_danger"), copy_path);
}

#[gpui::test]
fn a_stream_header_button_and_its_label_are_one_target(cx: &mut gpui::TestAppContext) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let mut followed = follow_with_options(cx, header_buttons(&clicked, Some("Checked".into())));
    let (labelled, unlabelled) = stream_button_bounds(&mut followed);
    let top = followed.scroll_top();
    let viewed = followed.target();

    assert!(
        labelled.size.width > unlabelled.size.width * 2.,
        "the label takes room beside the icon: {labelled:?}, and without one {unlabelled:?}"
    );
    let inset = unlabelled.size.width / 2.;
    for (part, x) in [
        ("icon", labelled.left() + inset),
        ("label", labelled.right() - inset),
    ] {
        followed
            .cx
            .simulate_click(gpui::point(x, labelled.center().y), Default::default());
        followed.draw();
        assert_eq!(
            clicked.borrow_mut().pop(),
            Some(unstaged(FILES[2])),
            "{part}"
        );
        assert_eq!(followed.scroll_top(), top);
        assert_eq!(followed.target(), viewed);
        assert_eq!(followed.picks.get(), 0);
    }
}

#[gpui::test]
fn a_blank_stream_header_button_label_leaves_the_icon_alone(cx: &mut gpui::TestAppContext) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let mut followed = follow_with_options(cx, header_buttons(&clicked, Some("   ".into())));
    let (regular, pinned) = stream_button_bounds(&mut followed);
    assert_eq!(regular.size, pinned.size);
}

#[gpui::test]
fn a_narrow_stream_heading_shows_a_labelled_header_button_as_its_icon_alone(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let mut followed = follow_with_options(cx, header_buttons(&clicked, Some("Checked".into())));
    let height = followed
        .cx
        .update(|window, _| window.viewport_size().height);
    followed.cx.simulate_resize(gpui::size(px(300.), height));
    let (labelled, unlabelled) = stream_button_bounds(&mut followed);

    assert_eq!(labelled.size, unlabelled.size);
    followed
        .cx
        .simulate_click(labelled.center(), Default::default());
    followed.draw();
    assert_eq!(clicked.borrow_mut().pop(), Some(unstaged(FILES[2])));
}

#[gpui::test]
fn a_stream_header_button_label_wider_than_its_heading_leaves_the_icon_alone(
    cx: &mut gpui::TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let wider_than_the_window = "Checked ".repeat(400);
    let options = header_buttons(&clicked, Some(wider_than_the_window.into()));
    let mut followed = follow_with_options(cx, options);
    let (labelled, unlabelled) = stream_button_bounds(&mut followed);

    assert_eq!(labelled.size, unlabelled.size);
}

#[gpui::test]
fn scrolling_reports_the_newly_viewed_file_once_and_moves_the_list_without_a_pick(
    cx: &mut gpui::TestAppContext,
) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    assert_eq!(followed.files_viewed(), Vec::new());

    followed.scroll_into(FILES[1]);
    for _ in 0..5 {
        followed.draw();
    }

    assert_eq!(followed.files_viewed(), vec![unstaged(FILES[1])]);
    let list = followed.list.clone();
    assert_eq!(
        followed
            .cx
            .update(|_, app| list.selected(app))
            .map(|change| change.path),
        Some(PathBuf::from(FILES[1]))
    );
    assert_eq!(followed.picks.get(), 0, "the pick callback did not run");
    assert_eq!(followed.targets_echoed(), Vec::new());

    let (pane, scrolled_to) = (followed.pane.clone(), followed.scroll_top());
    followed
        .cx
        .update(|_, app| pane.set_target(unstaged(FILES[1]), app));
    for _ in 0..5 {
        followed.draw();
    }
    assert_eq!(
        followed.targets_echoed(),
        Vec::new(),
        "naming the viewed file is not a new target"
    );
    assert_eq!(followed.files_viewed(), vec![unstaged(FILES[1])]);
    assert_eq!(followed.scroll_top(), scrolled_to);
}

#[gpui::test]
fn set_target_while_streaming_scrolls_to_the_file_in_the_streams_own_sessions(
    cx: &mut gpui::TestAppContext,
) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let own = followed.own_session();
    let pane = followed.pane.clone();
    followed.events.borrow_mut().clear();

    followed
        .cx
        .update(|_, app| pane.set_target(unstaged(FILES[1]), app));
    assert_eq!(followed.target(), Some(unstaged(FILES[1])));
    followed.settle("the named file under the viewport's top", |followed| {
        let (top, from, to) = (
            followed.scroll_top(),
            followed.top_of(FILES[1]),
            followed.top_of(FILES[2]),
        );
        from <= top && top < to && !followed.pane_is_loading()
    });

    let not_change_stops = |followed: &Followed| {
        followed
            .events
            .borrow()
            .iter()
            .filter(|event| !matches!(event, DiffPaneEvent::ChangeStops(_)))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        not_change_stops(&followed),
        vec![
            DiffPaneEvent::TargetChanged(Some(unstaged(FILES[1]))),
            DiffPaneEvent::Loaded,
        ]
    );
    assert_eq!(followed.target(), Some(unstaged(FILES[1])));
    let sessions = followed.sessions();
    assert!(sessions.len() > 1, "the stream loaded its sections");
    for (view, target, owner) in sessions {
        if view == own {
            assert_eq!(target, unstaged(FILES[0]), "the pane's own session");
            assert_eq!(owner, None);
        } else {
            assert_eq!(owner, Some(StreamOwner::HostedPane), "{target:?}");
        }
    }

    followed
        .cx
        .update(|_, app| pane.set_target(unstaged(FILES[1]), app));
    followed.draw();
    assert_eq!(not_change_stops(&followed).len(), 2);
}

#[gpui::test]
fn reveal_after_set_target_lands_in_the_named_file(cx: &mut gpui::TestAppContext) {
    const ASKED_LINE: u32 = 40;
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let pane = followed.pane.clone();

    followed.cx.update(|_, app| {
        pane.set_target(unstaged(FILES[1]), app);
        pane.reveal(DiffLineSide::New, ASKED_LINE, app);
    });
    let top_line = |followed: &mut Followed| {
        let pane = followed.pane.clone();
        followed
            .cx
            .update(|_, app| pane.scroll_anchor(app))
            .map(|anchor| anchor.line)
    };
    followed.settle("the asked line in the named file", |followed| {
        followed.scroll_top() > followed.top_of(FILES[1])
            && top_line(followed).is_some_and(|line| line <= ASKED_LINE)
    });
    for _ in 0..5 {
        followed.draw();
    }

    assert_eq!(followed.target(), Some(unstaged(FILES[1])));
    assert!(followed.scroll_top() > followed.top_of(FILES[1]));
    assert!(
        top_line(&mut followed).is_some_and(|line| line <= ASKED_LINE),
        "the file's first change, at line {EDITED_LINE}, did not take the viewport back"
    );
    let asked = DiffLineRange {
        side: DiffLineSide::New,
        start: ASKED_LINE,
        end: ASKED_LINE,
    };
    assert_eq!(
        followed.cx.update(|_, app| pane.text_for_range(asked, app)),
        Some(format!("{} {}", FILES[1], ASKED_LINE - 1))
    );
}

#[gpui::test]
fn a_selection_in_the_viewed_file_is_the_panes_selection(cx: &mut gpui::TestAppContext) {
    const SELECTED_ROW: usize = 12;
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    followed.scroll_into(FILES[2]);
    let viewed = unstaged(FILES[2]);
    followed.settle("the viewed file's rows", |followed| {
        !followed.pane_is_loading()
    });
    let stream = followed.stream();
    followed.events.borrow_mut().clear();

    followed.cx.update(|_, app| {
        let renderer = stream
            .read(app)
            .file_renderer(&viewed)
            .cloned()
            .expect("the viewed file's section");
        renderer.update(app, |pane, cx| {
            pane.diff_selection_anchor = Some(SELECTED_ROW);
            pane.diff_selection_range = Some((SELECTED_ROW, SELECTED_ROW));
            cx.notify();
        });
    });
    followed.draw();

    let pane = followed.pane.clone();
    let selection = followed.cx.update(|_, app| pane.selection(app));
    assert!(selection.is_some());
    assert_eq!(
        *followed.events.borrow(),
        vec![DiffPaneEvent::SelectionChanged(selection)]
    );
    let line = selection.unwrap().start;
    assert_eq!(
        followed.cx.update(|_, app| pane.selected_text(app)),
        Some(format!("{} {}", FILES[2], line - 1))
    );
}

#[gpui::test]
fn turning_the_stream_off_shows_the_viewed_file_alone(cx: &mut gpui::TestAppContext) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let own = followed.own_session();
    followed.scroll_into(FILES[2]);
    assert!(followed.cx.debug_bounds("diff_stream").is_some());
    followed.events.borrow_mut().clear();

    followed.store.dispatch(DiffStreamMsg::SetMode {
        mode: DiffSelectionMode::Single,
    });
    followed.settle("the pane's own session on the viewed file", |followed| {
        followed.sessions() == vec![(own, unstaged(FILES[2]), None)] && !followed.pane_is_loading()
    });

    assert!(followed.cx.debug_bounds("diff_stream").is_none());
    assert_eq!(followed.target(), Some(unstaged(FILES[2])));
    assert_eq!(followed.targets_echoed(), Vec::new());
    assert_eq!(followed.files_viewed(), Vec::new());
}

#[gpui::test]
fn letting_go_of_the_list_closes_the_streams_sessions(cx: &mut gpui::TestAppContext) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let own = followed.own_session();
    assert!(followed.sessions().len() > 1);

    let pane = followed.pane.clone();
    followed.cx.update(|_, app| pane.set_file_list(None, app));
    followed.settle("only the pane's own session", |followed| {
        followed.sessions() == vec![(own, unstaged(FILES[0]), None)]
    });
    assert!(followed.cx.debug_bounds("diff_stream").is_none());
}

#[gpui::test]
fn hosted_stream_header_modes_stay_local_across_section_loads(cx: &mut gpui::TestAppContext) {
    use crate::view::DiffViewMode;
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let owner = followed.view.clone();
    let defaults = |app: &App| {
        let prefs = &owner.read(app).ui_model.read(app).preferences.diff;
        (prefs.view_mode, prefs.content_mode)
    };
    let initial = followed.cx.update(|_, app| defaults(app));
    for id in ["diff_inline", "diff_collapsed"] {
        let control = followed
            .cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id}"));
        followed
            .cx
            .simulate_click(control.center(), gpui::Modifiers::default());
        followed.draw();
    }
    let stream = followed.stream();
    followed.cx.update(|_, app| {
        let renderer = stream
            .read(app)
            .file_renderer(&unstaged(FILES[0]))
            .unwrap()
            .read(app);
        assert_eq!(renderer.diff_content_mode, DiffContentMode::Collapsed);
        assert_eq!(defaults(app), initial);
    });
    let full = followed.cx.debug_bounds("diff_full").unwrap();
    followed
        .cx
        .simulate_click(full.center(), gpui::Modifiers::default());
    followed.draw();
    for file in [FILES[0], FILES[4], FILES[0]] {
        followed.scroll_into(file);
        followed.cx.update(|_, app| {
            let renderer = stream
                .read(app)
                .file_renderer(&unstaged(file))
                .unwrap()
                .read(app);
            assert_eq!(renderer.diff_view, DiffViewMode::Inline);
            assert_eq!(renderer.diff_content_mode, DiffContentMode::Full);
            assert_eq!(defaults(app), initial);
        });
    }
}

#[gpui::test]
fn the_hosted_path_menu_works_on_a_deferred_card_without_a_section_renderer(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{LineStats, UncommittedLineStats};
    use gitcomet_state::model::Loadable;
    let mut followed = follow_the_list(cx, DiffPanePolicy::read_only());
    let mut state = (*followed.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    repo.uncommitted_line_stats = Loadable::Ready(Arc::new(UncommittedLineStats {
        staged: Default::default(),
        unstaged: [(
            PathBuf::from(FILES[0]),
            LineStats::from((Some(6_000), Some(1))),
        )]
        .into_iter()
        .collect(),
    }));
    repo.unstaged_line_stats_rev += 1;
    followed.store.replace_snapshot_for_test(Arc::new(state));
    followed.settle("the deferred file", |followed| {
        followed.cx.debug_bounds("diff_stream_card").is_some()
    });
    let stream = followed.stream();
    assert!(followed.cx.update(|_, app| {
        stream
            .read(app)
            .file_renderer(&unstaged(FILES[0]))
            .is_none()
    }));
    let title = followed
        .cx
        .debug_bounds("diff_stream_section_path_0")
        .unwrap();
    followed
        .cx
        .simulate_click(title.center(), gpui::Modifiers::default());
    followed.draw();
    let labels = followed.cx.update(|_, app| {
        let host = followed.view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.open_menu_labels_for_test(cx))
    });
    assert!(
        labels.iter().any(|label| label == "Copy absolute path"),
        "{labels:?}"
    );
    assert!(
        !labels
            .iter()
            .any(|label| label == "Edit file" || label == "Stage file")
    );
}

#[gpui::test]
fn stacked_files_offer_stage_by_the_panes_policy_and_never_edit(cx: &mut gpui::TestAppContext) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    assert!(
        followed
            .cx
            .debug_bounds("diff_stream_section_stage_0")
            .is_some()
    );
    assert!(followed.cx.debug_bounds("diff_stream_file_edit").is_none());

    let pane = followed.pane.clone();
    followed
        .cx
        .update(|_, app| pane.set_policy(DiffPanePolicy::read_only(), app));
    followed.settle("the headings without Stage", |followed| {
        followed
            .cx
            .debug_bounds("diff_stream_section_stage_0")
            .is_none()
    });
    assert!(followed.cx.debug_bounds("diff_stream_file_edit").is_none());
}

/// A note under a stacked file's line, with a reply box.
struct Note {
    path: String,
    input: gpui::Entity<components::TextInput>,
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let path = self.path.clone();
        div()
            .w_full()
            .child(format!("Note on {}", self.path))
            .child(
                div()
                    .debug_selector(move || format!("note_input_{path}"))
                    .child(self.input.clone()),
            )
    }
}

/// An owner decorating each stacked file from its own records: line 1
/// annotated and noted under, a note view under line 2, and gutter clicks
/// recorded with the file they were made for. It reads the pane, its stream
/// and their renderers whenever it is asked, which panics while any of them
/// is being drawn.
#[derive(Clone, Default)]
struct StackOwner {
    pane: Rc<RefCell<Option<gpui::Entity<DiffPaneView>>>>,
    asked: Rc<RefCell<Vec<DiffTarget>>>,
    notes: Rc<RefCell<std::collections::BTreeMap<String, gpui::Entity<Note>>>>,
    /// Files given a second view under line 3.
    second_note: Rc<RefCell<std::collections::BTreeSet<String>>>,
    clicks: Rc<RefCell<Vec<(String, DiffLineSide, u32)>>>,
}

impl StackOwner {
    fn provider(&self) -> DiffFileDecorProvider {
        let owner = self.clone();
        Rc::new(move |file, app| owner.decor_of(file, app))
    }

    fn decor_of(&self, file: &DiffFile, app: &mut App) -> DiffFileDecor {
        if let Some(pane) = self.pane.borrow().as_ref() {
            let pane = pane.read(app);
            if let Some(stream) = pane.stream_for_test() {
                for renderer in stream.read(app).loaded_renderers() {
                    let _ = renderer.read(app).hosted_row_height();
                }
            }
        }
        let DiffFile::Target(target) = file else {
            return DiffFileDecor::default();
        };
        self.asked.borrow_mut().push(target.clone());
        let path = target.file_path().unwrap().display().to_string();
        let note = self
            .notes
            .borrow_mut()
            .entry(path.clone())
            .or_insert_with(|| {
                let shown = path.clone();
                app.new(|cx| Note {
                    path: shown,
                    input: components::TextInput::single_line("Reply", cx),
                })
            })
            .clone();
        let on_new = |line| DiffScrollAnchor {
            side: DiffLineSide::New,
            line,
        };
        let mut views = vec![DiffHostedView::block(on_new(2), note)];
        if self.second_note.borrow().contains(&path) {
            let second = app.new(|cx| Note {
                path: format!("{path}_second"),
                input: components::TextInput::single_line("Reply", cx),
            });
            views.push(DiffHostedView::block(on_new(3), second));
        }
        let (clicks, clicked) = (self.clicks.clone(), path.clone());
        DiffFileDecor {
            annotations: DiffAnnotations::new()
                .with(
                    DiffLineSide::New,
                    1,
                    DiffAnnotation::new(gpui::red()).with_label(path.clone()),
                )
                .into(),
            insets: vec![DiffInset::new(
                DiffLineSide::New,
                1,
                [format!("note on {path}").into()],
            )],
            views,
            on_gutter_click: Some(Rc::new(move |side, line, _| {
                clicks.borrow_mut().push((clicked.clone(), side, line))
            })),
            ..DiffFileDecor::default()
        }
    }

    fn asked_for(&self, path: &str) -> usize {
        self.asked
            .borrow()
            .iter()
            .filter(|target| **target == unstaged(path))
            .count()
    }
}

fn follow_the_list_for<'a>(cx: &'a mut gpui::TestAppContext, owner: &StackOwner) -> Followed<'a> {
    let followed = follow_the_list_decorated(cx, DiffPanePolicy::default(), Some(owner.provider()));
    *owner.pane.borrow_mut() = Some(followed.pane_entity());
    followed
}

impl Followed<'_> {
    fn released(&self) -> Vec<DiffTarget> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DiffPaneEvent::FileReleased(DiffFile::Target(target)) => Some(target.clone()),
                _ => None,
            })
            .collect()
    }

    /// The renderer and session id of `path`'s loaded section.
    fn section_of(&mut self, path: &str) -> (gpui::Entity<DiffRenderer>, u64) {
        let ix = self
            .streamed()
            .iter()
            .position(|key| key == Path::new(path))
            .expect("a streamed file");
        let stream = self.stream();
        self.cx.update(|_, app| {
            let stream = stream.read(app);
            let view = stream
                .loaded_sections()
                .into_iter()
                .find(|(at, _)| *at == ix)
                .map(|(_, view)| view.0)
                .expect("a loaded section");
            let renderer = stream.file_renderer(&unstaged(path)).cloned().unwrap();
            (renderer, view)
        })
    }

    fn decorated(&mut self, path: &str) -> bool {
        let (renderer, _) = self.section_of(path);
        self.cx
            .update(|_, app| renderer.read(app).hosted_view_states() > 0)
    }
}

/// Each stacked file shows its own decoration: its note in an inset row as
/// tall as its lines, its view under line 2, and a gutter whose click
/// reaches the handler made for that file.
#[gpui::test]
fn each_stacked_file_shows_its_own_decoration_and_runs_its_own_gutter_click(
    cx: &mut gpui::TestAppContext,
) {
    let owner = StackOwner::default();
    let mut followed = follow_the_list_for(cx, &owner);
    followed.settle("the first files decorated", |followed| {
        followed.decorated(FILES[0]) && followed.decorated(FILES[1])
    });

    for path in [FILES[0], FILES[1]] {
        followed.scroll_into(path);
        let (renderer, id) = followed.section_of(path);
        let note = owner.notes.borrow()[path].clone();
        let line = followed
            .cx
            .debug_bounds(selector(format!("hosted_diff_{id}_row_0")))
            .expect("line 1");
        let inset = followed
            .cx
            .debug_bounds(selector(format!("hosted_diff_{id}_row_1")))
            .expect("the note under line 1");
        assert!(inset.size.height > px(0.0), "{path}");
        assert_eq!(inset.size.height, line.size.height, "{path}");
        let (rows, listed) = followed.cx.update(|_, app| {
            renderer.update(app, |pane, _| {
                (pane.diff_visible_len(), pane.diff_list_len())
            })
        });
        assert!(listed >= rows + 2, "{path}: the note's row and the view's");
        let frame = format!("hosted_diff_{id}_view_{}", note.entity_id().as_u64());
        assert!(
            followed.cx.debug_bounds(selector(frame)).is_some(),
            "{path}: its own view"
        );
        click_with(
            followed.cx,
            selector(format!("hosted_diff_{id}_gutter_0")),
            Default::default(),
        );
        followed.cx.run_until_parked();
    }
    assert_eq!(
        *owner.clicks.borrow(),
        vec![
            (FILES[0].to_string(), DiffLineSide::New, 1),
            (FILES[1].to_string(), DiffLineSide::New, 1),
        ]
    );
}

/// A stacked file scrolled out of memory lets go of its decoration and is
/// asked for again when it loads again; a refresh asks again and lets go of
/// nothing; letting go of the list lets go of every stacked file. Every
/// decoration given is let go of once, but the one a refresh replaced and
/// the one the pane then shows its viewed file alone with.
#[gpui::test]
fn stacked_files_let_go_of_their_decoration_when_unloaded_but_not_on_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let owner = StackOwner::default();
    let mut followed = follow_the_list_for(cx, &owner);
    followed.settle("the first file decorated", |followed| {
        followed.decorated(FILES[0])
    });
    followed.scroll_into(FILES[4]);
    followed.settle("the first files let go of", |followed| {
        followed.released().contains(&unstaged(FILES[0]))
            && followed.released().contains(&unstaged(FILES[1]))
    });
    let released_of = |followed: &Followed, path: &str| {
        followed
            .released()
            .iter()
            .filter(|target| **target == unstaged(path))
            .count()
    };
    assert!(followed.decorated(FILES[4]));
    assert_eq!(
        released_of(&followed, FILES[4]) + 1,
        owner.asked_for(FILES[4]),
        "the last file holds the decoration it was last given"
    );
    let (released, asked) = (followed.released().len(), owner.asked_for(FILES[4]));

    let pane = followed.pane.clone();
    followed
        .cx
        .update(|_, app| pane.refresh_file(&DiffFile::Target(unstaged(FILES[4])), app));
    followed.draw();
    assert_eq!(owner.asked_for(FILES[4]), asked + 1);
    assert_eq!(
        followed.released().len(),
        released,
        "a refresh lets go of nothing"
    );

    let asked_for_the_first = owner.asked_for(FILES[0]);
    let stream = followed.stream();
    followed
        .cx
        .update(|_, app| stream.update(app, |stream, cx| stream.scroll_to(px(0.0), cx)));
    followed.settle("the first file asked for again", |_| {
        owner.asked_for(FILES[0]) == asked_for_the_first + 1
    });

    followed.cx.update(|_, app| pane.set_file_list(None, app));
    followed.settle("the pane's file alone", |followed| {
        followed.cx.debug_bounds("diff_stream").is_none()
    });
    let viewed = followed.target().expect("the viewed file");
    for path in FILES {
        let target = unstaged(path);
        let given = owner
            .asked
            .borrow()
            .iter()
            .filter(|t| **t == target)
            .count();
        let let_go = followed.released().iter().filter(|t| **t == target).count();
        let held = usize::from(target == viewed);
        let replaced_by_the_refresh = usize::from(path == FILES[4]);
        assert_eq!(given, let_go + held + replaced_by_the_refresh, "{path}");
    }
}

/// A refresh of a stacked file replaces its decoration in place: the view
/// still in it keeps its entity and frame, and the focus, caret and text
/// of the input in it.
#[gpui::test]
fn a_view_kept_across_refresh_file_in_a_stacked_file_keeps_its_entity_and_focus(
    cx: &mut gpui::TestAppContext,
) {
    let owner = StackOwner::default();
    let mut followed = follow_the_list_for(cx, &owner);
    followed.settle("the first file decorated", |followed| {
        followed.decorated(FILES[0])
    });
    followed.cx.update(|window, app| {
        window.activate_window();
        app.bind_keys([
            gpui::KeyBinding::new("left", crate::kit::Left, Some("TextInput")),
            gpui::KeyBinding::new("right", crate::kit::Right, Some("TextInput")),
        ])
    });
    followed.scroll_into(FILES[0]);
    let note = owner.notes.borrow()[FILES[0]].clone();
    let input = followed.cx.update(|_, app| note.read(app).input.clone());
    click_with(
        followed.cx,
        selector(format!("note_input_{}", FILES[0])),
        Default::default(),
    );
    followed.cx.simulate_keystrokes("a space b left");
    followed.draw();
    let (renderer, id) = followed.section_of(FILES[0]);
    let input_focus = followed.cx.update(|_, app| input.read(app).focus_handle());
    let frame = followed
        .cx
        .update(|_, app| renderer.read(app).hosted_view_focus(note.entity_id()));
    assert!(frame.is_some());
    assert!(
        followed
            .cx
            .update(|window, _| input_focus.is_focused(window))
    );
    let released = followed.released().len();

    owner.second_note.borrow_mut().insert(FILES[0].to_string());
    let pane = followed.pane.clone();
    followed
        .cx
        .update(|_, app| pane.refresh_file(&DiffFile::Target(unstaged(FILES[0])), app));
    followed.settle("the second note shown", |followed| {
        followed
            .cx
            .update(|_, app| renderer.read(app).hosted_view_states())
            == 2
    });

    assert_eq!(
        followed.released().len(),
        released,
        "a refresh lets go of nothing"
    );
    assert!(
        followed
            .cx
            .debug_bounds(selector(format!(
                "hosted_diff_{id}_view_{}",
                note.entity_id().as_u64()
            )))
            .is_some()
    );
    assert_eq!(
        followed
            .cx
            .update(|_, app| renderer.read(app).hosted_view_focus(note.entity_id())),
        frame
    );
    followed.cx.update(|window, app| {
        assert!(input_focus.is_focused(window));
        assert!(renderer.read(app).hosted_view_focused(window, app));
    });
    followed.cx.simulate_keystrokes("c");
    followed.draw();
    assert_eq!(
        followed
            .cx
            .update(|_, app| input.read(app).text().to_string()),
        "a cb"
    );
}

/// Each stacked file sends its own change stops, tagged with it, once it is
/// drawn.
#[gpui::test]
fn each_stacked_file_sends_its_own_change_stops(cx: &mut gpui::TestAppContext) {
    let mut followed = follow_the_list(cx, DiffPanePolicy::default());
    let stops_of = |followed: &Followed, path: &str| {
        followed
            .events
            .borrow()
            .iter()
            .rev()
            .find_map(|event| match event {
                DiffPaneEvent::ChangeStops(stops) if stops.target == unstaged(path) => {
                    Some(stops.count)
                }
                _ => None,
            })
    };
    followed.settle("the first file's stops", |followed| {
        stops_of(followed, FILES[0]).is_some()
    });
    followed.scroll_into(FILES[1]);
    followed.settle("the second file's stops", |followed| {
        stops_of(followed, FILES[1]).is_some()
    });
    assert_eq!(stops_of(&followed, FILES[0]), Some(1));
    assert_eq!(stops_of(&followed, FILES[1]), Some(1));
}

/// Dropping a pane while it streams lets go of every stacked file's
/// decoration it holds: each decoration given is let go of once, but the
/// one a refresh replaced.
#[gpui::test]
fn dropping_a_streaming_pane_lets_go_of_every_stacked_files_decoration(
    cx: &mut gpui::TestAppContext,
) {
    let owner = StackOwner::default();
    let mut followed = follow_the_list_for(cx, &owner);
    followed.settle("the first files decorated", |followed| {
        followed.decorated(FILES[0]) && followed.decorated(FILES[1])
    });
    let pane = followed.pane.clone();
    followed
        .cx
        .update(|_, app| pane.refresh_file(&DiffFile::Target(unstaged(FILES[0])), app));
    followed.draw();
    drop(pane);
    *owner.pane.borrow_mut() = None;
    let Followed {
        cx,
        pane,
        holder,
        events,
        ..
    } = followed;
    drop(pane);
    cx.update(|_, app| {
        let empty: gpui::AnyView = app.new(|_| gpui::Empty).into();
        holder.update(app, |holder, cx| {
            holder.0 = empty;
            cx.notify();
        })
    });
    let given_and_let_go = |path: &str| {
        let target = unstaged(path);
        let given = owner
            .asked
            .borrow()
            .iter()
            .filter(|t| **t == target)
            .count();
        let let_go = events
            .borrow()
            .iter()
            .filter(|event| {
                matches!(event, DiffPaneEvent::FileReleased(DiffFile::Target(t)) if *t == target)
            })
            .count();
        let replaced_by_the_refresh = usize::from(path == FILES[0]);
        (given, let_go + replaced_by_the_refresh)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while FILES.iter().any(|path| {
        let (given, let_go) = given_and_let_go(path);
        given != let_go
    }) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the releases"
        );
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(owner.asked_for(FILES[1]) > 0);
}
