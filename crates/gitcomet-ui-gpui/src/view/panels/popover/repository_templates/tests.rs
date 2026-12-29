use super::*;
use crate::test_support::git;
use crate::view::GitCometView;
use crate::view::PopoverKind;
use crate::view::panels::ContextMenuAction;
use crate::view::panels::tests::{
    app_state_with_repo, diff_renderer, opening_repo_state, push_test_state,
};
use crate::view::platform_open::take_recorded_launches;
use crate::view::repository_templates::TemplatesFolder;
use gitcomet_core::domain::RepositoryMode;
use gitcomet_core::services::GitBackend as _;
use gitcomet_git_gix::GixBackend;
use gitcomet_state::store::AppStore;
use std::time::{Duration, Instant};

const REPO: RepoId = RepoId(7522);

struct Fixture {
    dir: tempfile::TempDir,
    view: Entity<GitCometView>,
}

impl Fixture {
    fn open<'a>(
        cx: &'a mut gpui::TestAppContext,
        templates: &[(&str, &[u8])],
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        let folder = TemplatesFolder(Some(dir.path().join("templates")));
        cx.update(|cx| gitcomet_ui_kit::globals::set(cx, folder));
        let (store, events) = AppStore::new_test(Arc::new(GixBackend));
        store.disable_repo_monitors_for_test();
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut repo = opening_repo_state(REPO, &work);
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(RepositoryMode::WorkingTree);
        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            window.activate();
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, REPO), cx);
                view.store
                    .insert_repo_for_test(REPO, GixBackend.open(&work).unwrap());
                view.store.barrier_for_test().recv().unwrap();
            });
        });
        cx.run_until_parked();
        let fixture = Self { dir, view };
        for (name, contents) in templates {
            fixture.write(name, contents);
        }
        cx.update(|window, app| {
            fixture.view.update(app, |view, cx| {
                view.open_popover_centered(PopoverKind::repository_templates(REPO), window, cx);
            });
        });
        cx.run_until_parked();
        redraw(cx);
        (fixture, cx)
    }

    fn write(&self, name: &str, contents: &[u8]) {
        let folder = self.dir.path().join("templates");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), contents).unwrap();
    }

    fn host(&self, cx: &mut gpui::VisualTestContext) -> Entity<PopoverHost> {
        cx.update(|_, app| self.view.read(app).popover_host.clone())
    }

    /// The names on screen, each checked one marked with a plus.
    fn rows(&self, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        self.host(cx).read_with(cx, |host, _| {
            let templates = host
                .repository_templates
                .as_ref()
                .expect("the dialog is open");
            let shown = templates.rows.iter().map(|row| match row {
                Row::Heading(file) => file.name().to_owned(),
                Row::Template(index) => {
                    let listed = &templates.listed()[*index];
                    let mark = if listed.checked { "+" } else { "" };
                    format!("{mark}{}", listed.template.name)
                }
            });
            shown.collect()
        })
    }

    fn is_open(&self, cx: &mut gpui::VisualTestContext) -> bool {
        self.host(cx).read_with(cx, |host, _| host.is_open())
    }

    fn return_to_window(&self, cx: &mut gpui::VisualTestContext) {
        cx.deactivate_window();
        cx.update(|window, _| window.activate());
        cx.run_until_parked();
        redraw(cx);
    }

    #[track_caller]
    fn assert_written(&self, name: &str, expected: &str) {
        let path = self.dir.path().join("work").join(name);
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::fs::read_to_string(&path).unwrap_or_default() != expected {
            assert!(Instant::now() < deadline, "{name} was not written");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn redraw(cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    redraw(cx);
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    cx.run_until_parked();
}

fn press(cx: &mut gpui::VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    redraw(cx);
}

#[gpui::test]
fn chosen_templates_are_added_and_refused_ones_cannot_be_chosen(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(
        cx,
        &[
            ("Old.gitignore", b"\xff\xfea\0"),
            ("Rust.gitignore", b"target/\n"),
            ("Unity.gitattributes", b"*.png binary\n"),
        ],
    );
    let all = [".gitignore", "Old", "Rust", ".gitattributes", "Unity"];
    assert_eq!(fixture.rows(cx), all);
    click(cx, "repository_templates_go");
    assert!(fixture.is_open(cx), "nothing is chosen yet");

    for row in [
        "repository_template_1",
        "repository_template_2",
        "repository_template_4",
    ] {
        click(cx, row);
    }
    let chosen = [".gitignore", "Old", "+Rust", ".gitattributes", "+Unity"];
    assert_eq!(fixture.rows(cx), chosen);
    // The arrow keys pass the refused row by.
    press(cx, "home space");
    assert_eq!(fixture.rows(cx)[..3], [".gitignore", "Old", "Rust"]);
    press(cx, "up space");
    assert_eq!(fixture.rows(cx), chosen);
    press(cx, "enter");
    assert!(!fixture.is_open(cx));
    fixture.assert_written(".gitignore", "# Rust\ntarget/\n");
    fixture.assert_written(".gitattributes", "# Unity\n*.png binary\n");
}

#[gpui::test]
fn the_keyboard_filters_and_chooses(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(
        cx,
        &[
            ("Go.gitignore", b"bin/\n"),
            ("Node.gitignore", b"dist/\n"),
            ("Rust.gitignore", b"target/\n"),
            ("Unity.gitattributes", b"* text=auto\n"),
        ],
    );
    cx.simulate_input("U");
    cx.run_until_parked();
    let filtered = [".gitignore", "Rust", ".gitattributes", "Unity"];
    assert_eq!(fixture.rows(cx), filtered);
    // The second step passes the heading between the two files.
    press(cx, "enter down enter down space");
    let one = [".gitignore", "Rust", ".gitattributes", "+Unity"];
    assert_eq!(fixture.rows(cx), one);
    press(cx, "down home up space space");
    assert_eq!(fixture.rows(cx), one);

    press(cx, "shift-tab");
    cx.simulate_input("zzz");
    cx.run_until_parked();
    assert!(fixture.rows(cx).is_empty());
    press(cx, "down");
    // What is filtered away stays chosen.
    press(cx, "backspace backspace backspace backspace");
    assert_eq!(
        fixture.rows(cx),
        [
            ".gitignore",
            "Go",
            "Node",
            "Rust",
            ".gitattributes",
            "+Unity"
        ]
    );
    // Enter adds what is chosen, here from the filter.
    press(cx, "enter");
    assert!(!fixture.is_open(cx));
    fixture.assert_written(".gitattributes", "# Unity\n* text=auto\n");
}

#[gpui::test]
fn the_arrow_keys_show_the_heading_above_a_row(cx: &mut gpui::TestAppContext) {
    let names = (10..90).map(|n| format!("Name {n}.gitignore"));
    let names = names.collect::<Vec<_>>();
    let mut templates = names
        .iter()
        .map(|name| (name.as_str(), b"x\n".as_slice()))
        .collect::<Vec<_>>();
    templates.push(("Name 05.gitignore", b""));
    let (fixture, cx) = Fixture::open(cx, &templates);
    let top = |cx: &mut gpui::VisualTestContext| {
        fixture.host(cx).read_with(cx, |host, _| {
            let templates = host.repository_templates.as_ref().unwrap();
            templates.scroll.logical_scroll_top().item_ix
        })
    };
    press(cx, "down end");
    assert!(top(cx) > 10);
    press(cx, "home");
    assert_eq!(top(cx), 0);
    press(cx, "enter");
    assert!(fixture.is_open(cx), "nothing is chosen yet");
}

#[gpui::test]
fn files_put_in_the_folder_appear_when_the_user_returns(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, &[]);
    assert!(fixture.rows(cx).is_empty());
    assert!(cx.debug_bounds("repository_templates_list").is_none());
    fixture.write("Node.gitignore", b"dist/\n");
    fixture.write("Rust.gitignore", b"target/\n");
    fixture.return_to_window(cx);
    assert_eq!(fixture.rows(cx), [".gitignore", "Node", "Rust"]);
    // The filter takes the focus, so typing works at once.
    cx.simulate_input("rust");
    cx.run_until_parked();
    assert_eq!(fixture.rows(cx), [".gitignore", "Rust"]);
    press(cx, "down space");

    fixture.write("Rust.gitignore", b"/target\n");
    fixture.write("Rust again.gitignore", b"target/\n");
    fixture.write("Rust.gitattributes", b"*.rs text\n");
    fixture.return_to_window(cx);
    let same_name = ["+Rust", "Rust again", ".gitattributes", "Rust"];
    assert_eq!(fixture.rows(cx)[1..], same_name);
    click(cx, "repository_template_2");
    fixture.write("Rust again.gitignore", b"");
    fixture.return_to_window(cx);
    assert_eq!(
        fixture.rows(cx)[1..],
        same_name,
        "it can't be used any more"
    );
    click(cx, "repository_templates_go");
    fixture.assert_written(".gitignore", "# Rust\n/target\n");
}

#[gpui::test]
fn the_folder_can_be_opened_before_it_exists(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, &[]);
    let folder = fixture.dir.path().join("templates");
    take_recorded_launches();
    click(cx, "repository_templates_folder");
    assert_eq!(take_recorded_launches(), [Launch::UserFolder(folder)]);
    assert!(fixture.is_open(cx));
}

#[gpui::test]
fn the_buttons_stay_in_place_while_the_list_is_filtered(cx: &mut gpui::TestAppContext) {
    let names = (10..18).map(|n| format!("Name {n}.gitignore"));
    let names = names.collect::<Vec<_>>();
    let templates = names.iter().map(|name| (name.as_str(), b"x\n".as_slice()));
    let (fixture, cx) = Fixture::open(cx, &templates.collect::<Vec<_>>());
    let button = |cx: &mut gpui::VisualTestContext| {
        redraw(cx);
        cx.debug_bounds("repository_templates_go").unwrap().origin.y
    };
    let before = button(cx);
    cx.simulate_input("1");
    cx.simulate_input("7");
    cx.run_until_parked();
    assert_eq!(fixture.rows(cx).len(), 2);
    assert_eq!(button(cx), before);
    cx.simulate_input("7");
    cx.run_until_parked();
    assert!(fixture.rows(cx).is_empty());
    assert_eq!(button(cx), before);

    // The kept height goes with the filter.
    for name in &names[2..] {
        std::fs::remove_file(fixture.dir.path().join("templates").join(name)).unwrap();
    }
    press(cx, "backspace backspace backspace");
    fixture.return_to_window(cx);
    assert_eq!(fixture.rows(cx).len(), 3);
    assert!(button(cx) < before);
}

#[gpui::test]
fn another_dialog_over_this_one_ends_it(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, &[("Rust.gitignore", b"target/\n")]);
    let other = PopoverKind::RebaseOntoConfirm {
        repo_id: REPO,
        onto: "main".into(),
    };
    cx.update(|window, app| {
        fixture.view.update(app, |view, cx| {
            view.open_popover_centered(other.clone(), window, cx);
        });
    });
    cx.run_until_parked();
    fixture.host(cx).read_with(cx, |host, _| {
        assert!(host.is_kind_open(&other));
        assert!(host.repository_templates.is_none());
    });
}

#[gpui::test]
fn the_dialog_closes_with_its_repository(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, &[("Rust.gitignore", b"target/\n")]);
    let other = RepoId(7523);
    let repo = opening_repo_state(other, &fixture.dir.path().join("other"));
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, other), cx);
        });
    });
    cx.run_until_parked();
    assert!(!fixture.is_open(cx));
}

#[gpui::test]
fn only_the_working_tree_root_offers_templates(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, &[]);
    let entry = |path: &str, mode, cx: &mut gpui::VisualTestContext| {
        let work = fixture.dir.path().join("work");
        let mut repo = opening_repo_state(REPO, &work);
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(mode);
        cx.update(|_, app| {
            fixture.view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, REPO), cx);
            });
        });
        cx.run_until_parked();
        fixture.host(cx).update(cx, |host, cx| {
            let menu = PopoverKind::FileBrowserFolderMenu {
                repo_id: REPO,
                path: path.into(),
                is_expanded: false,
            };
            let model = host.context_menu_model(&menu, cx).unwrap();
            model.items.iter().find_map(|item| match item {
                super::super::ContextMenuItem::Entry {
                    action,
                    disabled_reason,
                    ..
                } => matches!(&**action, ContextMenuAction::OpenPopover { kind }
                    if *kind == PopoverKind::repository_templates(REPO))
                .then(|| disabled_reason.is_none()),
                _ => None,
            })
        })
    };
    assert_eq!(entry("", RepositoryMode::WorkingTree, cx), Some(true));
    assert_eq!(entry("src", RepositoryMode::WorkingTree, cx), None);
    assert_eq!(entry("", RepositoryMode::Bare, cx), Some(false));
}

#[gpui::test]
fn unsaved_edits_to_a_file_are_pointed_out_before_anything_is_checked(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::open(
        cx,
        &[
            ("Rust.gitignore", b"target/\n"),
            ("Unity.gitattributes", b"* text=auto\n"),
        ],
    );
    assert!(cx.debug_bounds("unsaved_edits_.gitignore").is_none());
    let renderer = diff_renderer(cx, &fixture.view);
    renderer.update(cx, |pane, cx| {
        let edited = pane.document_identity(REPO, Path::new(".gitignore"));
        pane.editor_documents
            .retain_for_tests(edited.unwrap(), REPO, "unsaved".into(), cx);
    });
    fixture.host(cx).update(cx, |_, cx| cx.notify());
    redraw(cx);
    assert!(cx.debug_bounds("unsaved_edits_.gitignore").is_some());
    assert!(cx.debug_bounds("unsaved_edits_.gitattributes").is_none());
}
