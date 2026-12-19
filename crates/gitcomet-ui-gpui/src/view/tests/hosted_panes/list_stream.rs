//! A hosted pane that follows a hosted file list as one stream of its files.

use super::*;
use crate::view::DiffContentMode;
use crate::view::hosted::diff_pane::DiffPaneView;
use crate::view::hosted::file_list::FileListView;
use crate::view::panes::diff::stream::DiffStreamView;
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_extension_api::{
    DiffLineRange, DiffPaneEvent, FileList, FileListFilterChip, FileListGroups, FileListMode,
    FileListSort, FileListVisible,
};
use gitcomet_state::diff_session::{DiffStreamMsg, DiffViewId, StreamOwner};
use gitcomet_state::model::DiffSelectionMode;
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
    store: AppStore,
    view: gpui::Entity<GitCometView>,
    cx: &'a mut gpui::VisualTestContext,
    pane: DiffPane,
    list: FileList,
    events: Rc<RefCell<Vec<DiffPaneEvent>>>,
    picks: Rc<Cell<usize>>,
}

fn follow_the_list(cx: &mut gpui::TestAppContext, policy: DiffPanePolicy) -> Followed<'_> {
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
                    policy,
                    on_event: Some(Rc::new(move |event, _| seen.borrow_mut().push(event))),
                    ..DiffPaneOptions::default()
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
    let (_holder, cx) = cx.add_window_view(move |_, _| PaneHolder(shown));
    let mut followed = Followed {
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
        let top = self.top_of(path) + px(1.0);
        let stream = self.stream();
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
        list_entity.update(app, |list, cx| {
            list.test_apply_chip(0);
            cx.notify();
        });
    });
    expect(
        &mut followed,
        "the filter chip",
        paths(&[FILES[4], FILES[0]]),
    );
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

    assert_eq!(
        *followed.events.borrow(),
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
    assert_eq!(followed.events.borrow().len(), 2);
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
