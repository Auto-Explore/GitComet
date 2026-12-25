use super::*;
use gitcomet_extension_api::{DiffLayout, DiffLineRange, DiffSelectionAction};
use gitcomet_ui_kit::test_support::TestWindows as _;

#[cfg(target_os = "linux")]
#[path = "hosted_context_capture.rs"]
mod capture;

#[gpui::test]
fn hosted_comparison_menu_keeps_the_merge_base_and_rename_source(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;
    use gitcomet_core::services::ComparisonOptions;

    let dir = repository_with_edits();
    let root = dir.path();
    let base = CommitId(head(root).into());
    git(root, &["commit", "-qam", "main changes both files"]);
    let from = CommitId(head(root).into());
    git(root, &["checkout", "-qb", "topic", "HEAD^"]);
    git(root, &["mv", "a.rs", "renamed.rs"]);
    git(root, &["commit", "-qm", "rename on topic"]);
    let tip = CommitId(head(root).into());
    let (_dir, store, view, app_cx) = open_repository_in(cx, Arc::new(TestBackend), dir);
    let list = app_cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        host.create_file_list(
            &repository,
            ChangeSource::comparison(from, Some(tip.clone()), ComparisonOptions::merge_base()),
            |_, _, _| {},
            app,
        )
        .unwrap()
    });
    settle(app_cx, &view, &store, "the topic changes", |cx| {
        cx.update(|_, app| !list.is_loading(app))
    });
    let id = store.snapshot().repos[0]
        .change_lists
        .keys()
        .next()
        .unwrap()
        .0;
    let (_holder, cx) = cx.open_view(|_, _| PaneHolder(list.view()));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let row = selector(format!("hosted_file_list_{id}_file_renamed.rs"));
    let center = cx.debug_bounds(row).unwrap().center();
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    let menu = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    let Some(PopoverKind::ChangeFileMenu { target, kind, .. }) = menu else {
        panic!("expected the comparison file menu")
    };
    assert_eq!(kind, FileStatusKind::Renamed);
    assert_eq!(
        target,
        DiffTarget::commit_range(base, Some(tip), Some("renamed.rs".into()))
    );
    assert_eq!(target.old_file_path(), Some(Path::new("a.rs")));
}

#[gpui::test]
fn context_actions_target_the_clicked_side_or_its_selection_and_reject_stale_menus(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, cx) = open_repository(cx);
    let acted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = acted.clone();
    let pane = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        TestPane::create(
            DiffPaneOptions {
                layout: DiffLayout::Split,
                ..Default::default()
            },
            gitcomet_extension_api::DiffFileDecor {
                context_actions: vec![DiffSelectionAction::new("Inspect", move |range, _| {
                    record.borrow_mut().push(range)
                })],
                ..Default::default()
            },
            |options| {
                host.create_snapshot_pane(
                    DiffSnapshot::new(
                        "notes.txt",
                        "one\ntwo\nthree\nfour\n",
                        "one\nTWO\nthree\nfour\n",
                    ),
                    options,
                    app,
                )
                .unwrap()
            },
        )
    });
    settle(cx, &view, &store, "snapshot", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    let renderer = hosted_renderer(cx, &pane);
    let actions = cx.update(|_, app| {
        renderer.update(app, |renderer, cx| {
            renderer.ensure_diff_visible_indices();
            let row = |line| {
                (0..renderer.diff_visible_len())
                    .find(|row| renderer.hosted_line_numbers(*row).1 == Some(line))
                    .unwrap()
            };
            let (two, three, four) = (row(2), row(3), row(4));
            renderer.select_hosted_row(two, false);
            renderer.select_hosted_row(three, true);
            [
                renderer.hosted_context_actions(three, DiffTextRegion::SplitRight, cx)[0].clone(),
                renderer.hosted_context_actions(four, DiffTextRegion::SplitRight, cx)[0].clone(),
                renderer.hosted_context_actions(two, DiffTextRegion::SplitLeft, cx)[0].clone(),
            ]
        })
    });
    for action in &actions {
        cx.update(|_, app| action.invoke(app));
        cx.run_until_parked();
    }
    assert_eq!(
        *acted.borrow(),
        [
            DiffLineRange {
                side: DiffLineSide::New,
                start: 2,
                end: 3
            },
            DiffLineRange {
                side: DiffLineSide::New,
                start: 4,
                end: 4
            },
            DiffLineRange {
                side: DiffLineSide::Old,
                start: 2,
                end: 2
            },
        ]
    );
    assert_eq!(
        cx.update(|_, app| pane.text_for_range(
            DiffLineRange {
                side: DiffLineSide::Old,
                start: 2,
                end: 2
            },
            app
        )),
        Some("two".into())
    );
    cx.update(|_, app| pane.set_context_actions(Vec::new(), app));
    cx.update(|_, app| actions[0].invoke(app));
    cx.run_until_parked();
    assert_eq!(acted.borrow().len(), 3);
    cx.update(|_, app| {
        pane.set_snapshot(
            DiffSnapshot::new("blank.txt", "\n\nfoo\n", "\n\nbar\n"),
            app,
        )
    });
    settle(cx, &view, &store, "blank-line snapshot", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    assert_eq!(
        cx.update(|_, app| pane.text_for_range(
            DiffLineRange {
                side: DiffLineSide::Old,
                start: 1,
                end: 3
            },
            app
        )),
        Some("\n\nfoo".into())
    );
    assert_eq!(
        cx.update(|_, app| pane.text_for_range(
            DiffLineRange {
                side: DiffLineSide::Old,
                start: 2,
                end: 100
            },
            app
        )),
        None
    );
}

#[gpui::test]
fn inline_structural_selection_uses_the_old_text_it_draws(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository(cx);
    let acted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = acted.clone();
    let pane = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        TestPane::create(
            DiffPaneOptions {
                layout: DiffLayout::Inline,
                engine_override: Some(gitcomet_core::diff_engine::DiffEngine::Difftastic),
                ..Default::default()
            },
            gitcomet_extension_api::DiffFileDecor {
                context_actions: vec![DiffSelectionAction::new("Inspect", move |range, _| {
                    record.borrow_mut().push(range)
                })],
                ..Default::default()
            },
            |options| {
                host.create_snapshot_pane(
                    DiffSnapshot::new(
                        "code.rs",
                        "pub fn first() {}\npub fn second() {}\n",
                        "fn first() {}\nfn second() {}\n",
                    ),
                    options,
                    app,
                )
                .unwrap()
            },
        )
    });
    settle(cx, &view, &store, "structural snapshot", |cx| {
        cx.update(|_, app| !pane.is_loading(app))
    });
    let renderer = hosted_renderer(cx, &pane);
    let action = cx.update(|_, app| {
        renderer.update(app, |renderer, cx| {
            renderer.ensure_diff_visible_indices();
            let old_rows: Vec<_> = (0..renderer.diff_visible_len())
                .filter(|row| renderer.hosted_line_numbers(*row).0.is_some())
                .collect();
            assert_eq!(old_rows.len(), 2);
            assert_eq!(
                renderer.hosted_line_numbers(old_rows[0]),
                (Some(1), Some(1))
            );
            renderer.select_hosted_row(old_rows[0], false);
            renderer.select_hosted_row(old_rows[1], true);
            renderer.hosted_context_actions(old_rows[1], DiffTextRegion::Inline, cx)[0].clone()
        })
    });
    cx.update(|_, app| action.invoke(app));
    cx.run_until_parked();
    assert_eq!(
        *acted.borrow(),
        [DiffLineRange {
            side: DiffLineSide::Old,
            start: 1,
            end: 2
        }]
    );
}
