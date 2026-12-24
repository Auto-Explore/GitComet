use super::*;
use crate::view::NestedReposChoice;
use crate::view::nested_repos::NestedRepoRow;

fn choice() -> NestedReposChoice {
    NestedReposChoice {
        repo_id: RepoId(1),
        parent_name: "parent".into(),
        repos: ["a", "b", "c"]
            .into_iter()
            .map(|name| NestedRepoRow {
                path: std::env::temp_dir().join(format!("nested-parent-{name}")),
                relative_path: name.into(),
            })
            .collect(),
        truncated: true,
    }
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn confirming_the_checklist_opens_exactly_the_checked_paths(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let choice = choice();
    let expected = [choice.repos[0].path.clone(), choice.repos[2].path.clone()];
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(
                    PopoverKind::NestedReposChoice(Arc::new(choice.clone())),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("nested_repos_list").is_some());
    click(cx, "nested_repo_row_1");
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, _| {
                assert_eq!(host.checked_nested_repos(&choice), expected);
            });
        });
    });
    click(cx, "nested_repos_open");
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, _| {
            let mut opened: Vec<_> = this
                .pending_repo_open_reservations
                .keys()
                .filter(|path| path.starts_with(std::env::temp_dir()))
                .cloned()
                .collect();
            opened.sort();
            assert_eq!(opened, expected);
        });
    });
}
