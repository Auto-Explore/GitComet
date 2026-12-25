//! A repository view's own details and sidebar tabs: listed only with the
//! view, opened when it opens, giving way when it is left; selected and
//! revealed on request; and markdown rendered for an extension's views.

use super::*;
use crate::view::extension_host;
use gitcomet_extension_api::*;
use gitcomet_ui_kit::test_support::VisualTestContext;

const EXTENSION: &str = "com.example.panels";

pub(super) fn id(local: &'static str) -> ContributionId {
    ExtensionId::new(EXTENSION)
        .unwrap()
        .contribution(local)
        .unwrap()
}

/// A view with a details tab and a sidebar tab of its own, and a details
/// tab listed everywhere.
pub(super) struct Panels;

impl Extension for Panels {
    fn id(&self) -> ExtensionId {
        ExtensionId::new(EXTENSION).unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        let view = |selector: &'static str| {
            move |_: RepositoryViewContext, _: &mut Window, cx: &mut App| {
                cx.new(|_| Labelled(selector)).into()
            }
        };
        let review = ViewTarget::Extension(id("review"));
        registrar
            .repository_view(
                "review",
                RepositoryViewDescriptor::new("Review", "icons/history.svg", view("panels_review")),
            )
            .details_tab(
                "notes",
                DetailsTabDescriptor::new("Notes", view("panels_notes"))
                    .with_view(review.clone())
                    .opens_with_view(),
            )
            .details_tab(
                "always",
                DetailsTabDescriptor::new("Always", view("panels_always")),
            )
            .details_tab(
                "doc",
                DetailsTabDescriptor::new("Doc", |context, _, cx| {
                    let markdown = context.window.create_markdown_view(cx).unwrap();
                    markdown.set_source("# Heading\n\nA paragraph with `code`.\n", cx);
                    cx.new(|_| Wrapped(markdown.view())).into()
                }),
            )
            .sidebar_tab(
                "files",
                SidebarTabDescriptor::new("Changed files", view("panels_files"))
                    .with_view(review.clone())
                    .opens_with_view(),
            )
            .sidebar_tab(
                "extra-history",
                SidebarTabDescriptor::new(
                    "Additional repository history",
                    view("panels_extra_history"),
                )
                .with_view(review),
            )
            // A view whose own details tab replaces the pane's Details.
            .repository_view(
                "inspect",
                RepositoryViewDescriptor::new(
                    "Inspect",
                    "icons/history.svg",
                    view("panels_inspect"),
                )
                .with_panel_content(PanelArea::Details, PanelContentPolicy::ExtensionsOnly)
                .with_panel_content(PanelArea::Sidebar, PanelContentPolicy::ExtensionsOnly),
            )
            .details_tab(
                "facts",
                DetailsTabDescriptor::new("Facts", view("panels_facts"))
                    .with_view(ViewTarget::Extension(id("inspect")))
                    .opens_with_view(),
            )
            .details_tab(
                "diff",
                DetailsTabDescriptor::new("Diff", |context, _, cx| {
                    let reply = cx.new(|cx| Reply(components::TextInput::single_line("Reply", cx)));
                    let anchor = DiffScrollAnchor {
                        side: DiffLineSide::New,
                        line: 1,
                    };
                    let pane = context
                        .window
                        .create_snapshot_pane(
                            DiffSnapshot::new("a.rs", "old\n", "new\n"),
                            DiffPaneOptions {
                                file_decor: Some(std::rc::Rc::new(move |_, _| DiffFileDecor {
                                    views: vec![DiffHostedView::block(anchor, reply.clone())],
                                    ..Default::default()
                                })),
                                ..Default::default()
                            },
                            cx,
                        )
                        .unwrap();
                    cx.new(|_| Wrapped(pane.view())).into()
                }),
            )
            .panel_tab(
                PanelArea::Sidebar,
                "inspect-files",
                PanelTabDescriptor::new("Files", view("panels_inspect_files"))
                    .with_icon("icons/file.svg")
                    .with_view(ViewTarget::Extension(id("inspect"))),
            );
    }
}

/// An extension's own view around a host pane.
struct Wrapped(gpui::AnyView);

impl gpui::Render for Wrapped {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

struct Reply(gpui::Entity<components::TextInput>);

impl gpui::Render for Reply {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "inline_reply".into())
            .child(self.0.clone())
    }
}

struct Labelled(&'static str);

impl gpui::Render for Labelled {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .debug_selector(move || selector.to_string())
            .size_full()
    }
}

pub(super) fn open_view(
    cx: &mut gpui::TestAppContext,
) -> (gpui::Entity<GitCometView>, &mut VisualTestContext) {
    let registry = Registry::build(vec![Box::new(Panels)]).unwrap();
    cx.update(|app| extension_host::install(registry, app));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/extension-view-panels"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            test_support::push_test_state(this, state, cx)
        });
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    test_support::redraw(cx);
    (view, cx)
}

pub(super) fn shows(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
    click_debug_selector(cx, selector);
    cx.run_until_parked();
    test_support::redraw(cx);
}

#[gpui::test]
fn review_cycle_uses_the_mounted_extension_and_skips_replaced_details(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_view(cx);
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            let mut state = (*root.state).clone();
            state.repos[0].status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: Arc::new(vec![]),
                    unstaged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: "changed.rs".into(),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            test_support::push_test_state(root, Arc::new(state), cx);
            root.set_details_collapsed(false, cx);
        });
    });
    test_support::redraw(cx);
    assert!(cx.update(|_, app| {
        !view
            .read(app)
            .details_pane
            .read(app)
            .visible_review_focus_handles()
            .is_empty()
    }));
    click(cx, "repository_view_0");
    assert!(shows(cx, "panels_review"));
    cx.update(|window, app| {
        let sidebar = view.read(app).sidebar_pane.read(app).sidebar_focus.clone();
        window.focus(&sidebar, app);
        view.update(app, |root, cx| {
            root.navigate_review(
                crate::view::review_navigation::ReviewNavigation::Cycle(false),
                window,
                cx,
            )
        });
    });
    test_support::redraw(cx);
    assert!(cx.update(|window, app| view.read(app).repository_view_focus.is_focused(window)));
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.navigate_review(
                crate::view::review_navigation::ReviewNavigation::Cycle(false),
                window,
                cx,
            )
        });
    });
    test_support::redraw(cx);
    assert!(cx.update(|window, app| {
        view.read(app)
            .sidebar_pane
            .read(app)
            .sidebar_focus
            .is_focused(window)
    }));
}

#[gpui::test]
fn a_views_own_tabs_open_with_it_and_give_way_when_it_is_left(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_view(cx);
    // History lists only the tab that belongs to every view.
    assert!(!shows(cx, "details_tab_0"), "Notes belongs to Review");
    assert!(shows(cx, "details_tab_1"));
    assert!(!shows(cx, "sidebar_tab_extension_0"));
    assert!(shows(cx, "sidebar_tab_branches"));

    click(cx, "repository_view_0");
    assert!(shows(cx, "panels_review"));
    assert!(shows(cx, "details_tab_0"));
    assert!(shows(cx, "panels_notes"), "Notes opens with Review");
    assert!(shows(cx, "sidebar_tab_extension_0"));
    assert!(
        shows(cx, "panels_files"),
        "Changed files opens with Review, after Branches and Files"
    );
    let files = cx.debug_bounds("sidebar_tab_files").unwrap();
    let changed = cx.debug_bounds("sidebar_tab_extension_0").unwrap();
    assert!(files.right() <= changed.left());

    click(cx, "repository_view_history");
    assert!(!shows(cx, "panels_notes"));
    assert!(!shows(cx, "details_tab_0"));
    assert!(!shows(cx, "panels_files"));
    assert!(!shows(cx, "sidebar_tab_extension_0"));
    assert!(!shows(cx, "sidebar_extension_tab_content"));

    // What was selected before the view opened comes back after it.
    click(cx, "details_tab_1");
    assert!(shows(cx, "panels_always"));
    click(cx, "repository_view_0");
    assert!(shows(cx, "panels_notes"));
    click(cx, "repository_view_history");
    assert!(shows(cx, "panels_always"));
}

/// A view that replaces Details lists only contributed tabs while it shows,
/// and Details comes back, selected as before, when it is left.
#[gpui::test]
fn a_view_can_replace_the_details_tab(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_view(cx);
    assert!(shows(cx, "details_tab_details"));

    click(cx, "repository_view_1");
    assert!(shows(cx, "panels_inspect"));
    assert!(!shows(cx, "details_tab_details"), "no Details in Inspect");
    assert!(shows(cx, "details_tab_3"), "its own tab");
    assert!(shows(cx, "panels_facts"), "and that tab shows");
    assert!(shows(cx, "details_tab_1"), "tabs for every view stay");
    click(cx, "details_tab_1");
    assert!(shows(cx, "panels_always"));
    click(cx, "details_tab_3");
    assert!(shows(cx, "panels_facts"));

    // Review keeps Details beside its own tab.
    click(cx, "repository_view_0");
    assert!(shows(cx, "details_tab_details"));
    assert!(shows(cx, "panels_notes"));

    click(cx, "repository_view_history");
    assert!(shows(cx, "details_tab_details"));
    assert!(!shows(cx, "panels_facts"));
    assert!(!shows(cx, "details_tab_3"));
}

/// The sidebar's own tabs and a contributed one, clicked in turn. Each click
/// runs inside the sidebar's update, and choosing a tab updates the sidebar
/// again, so the choice has to wait until the click is handled.
#[gpui::test]
fn clicking_between_the_sidebars_tabs_and_a_contributed_one(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = open_view(cx);
    click(cx, "repository_view_0");
    assert!(shows(cx, "panels_files"));

    click(cx, "sidebar_tab_branches");
    assert!(!shows(cx, "panels_files"));
    assert!(!shows(cx, "sidebar_extension_tab_content"));
    assert!(shows(cx, "sidebar_tab_extension_0"), "still listed");

    click(cx, "sidebar_tab_extension_0");
    assert!(shows(cx, "panels_files"));

    click(cx, "sidebar_tab_files");
    assert!(!shows(cx, "panels_files"));
    click(cx, "sidebar_tab_extension_0");
    assert!(shows(cx, "panels_files"));
}

fn shortcut_target(
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
) -> Option<gpui::Entity<DiffRenderer>> {
    cx.update(|window, app| view.read(app).diff_shortcut_target(window, app))
}

#[gpui::test]
fn diff_shortcuts_follow_the_visible_extension_details_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    cx.update(|_, app| crate::app::bind_app_keys_for_test(app));
    click(cx, "repository_view_1");
    assert!(shortcut_target(&view, cx).is_none());
    click(cx, "details_tab_4");
    let diff = shortcut_target(&view, cx).expect("hosted diff in Details");
    assert_ne!(diff, test_support::diff_renderer(cx, &view));
    cx.update(|window, app| window.focus(&view.read(app).repository_view_focus.clone(), app));
    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    assert!(cx.update(|window, app| diff.read(app).diff_panel_focus_handle.is_focused(window)));
    cx.simulate_keystrokes("shift-f6");
    cx.run_until_parked();
    assert!(cx.update(|window, app| view.read(app).repository_view_focus.is_focused(window)));
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    assert!(cx.update(|_, app| diff.read(app).diff_search_active));
    click(cx, "details_tab_3");
    assert!(shortcut_target(&view, cx).is_none());
    click(cx, "details_tab_4");
    assert_eq!(shortcut_target(&view, cx), Some(diff));
    cx.update(|_, app| view.update(app, |root, cx| root.set_details_collapsed(true, cx)));
    test_support::redraw(cx);
    assert!(shortcut_target(&view, cx).is_none());
    click(cx, "repository_view_history");
    assert_eq!(
        shortcut_target(&view, cx),
        Some(test_support::diff_renderer(cx, &view))
    );
}

#[gpui::test]
fn a_reply_in_the_details_diff_keeps_its_keys(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    cx.update(|_, app| {
        crate::app::bind_app_keys_for_test(app);
        crate::app::bind_text_input_keys_for_test(app);
        crate::app::install_global_diff_navigation_actions_for_test(app);
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
    });
    click(cx, "repository_view_1");
    click(cx, "details_tab_4");
    let diff = shortcut_target(&view, cx).unwrap();
    click(cx, "inline_reply");
    assert!(cx.update(|window, app| diff.read(app).hosted_view_focused(window, app)));
    let selection =
        |cx: &mut VisualTestContext| cx.update(|_, app| diff.read(app).diff_selection_anchor);
    let before = selection(cx);
    for key in ["f7", "shift-f7", "f2", "f3"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(
            selection(cx),
            before,
            "{key} moved the diff behind the reply"
        );
    }
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    assert!(!cx.update(|_, app| diff.read(app).diff_search_active));
    assert!(cx.update(|window, app| diff.read(app).hosted_view_focused(window, app)));
    cx.update(|window, app| window.focus(&view.read(app).repository_view_focus.clone(), app));
    cx.simulate_keystrokes("f7");
    cx.run_until_parked();
    assert_ne!(
        selection(cx),
        before,
        "F7 should navigate from the repository view"
    );
}

#[gpui::test]
fn beside_history_the_details_diff_takes_shortcuts_only_while_focused(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_view(cx);
    cx.update(|_, app| crate::app::bind_app_keys_for_test(app));
    click(cx, "details_tab_4");
    let history = test_support::diff_renderer(cx, &view);
    cx.update(|window, app| {
        let focus = view.read(app).preferred_main_focus(app).unwrap();
        window.focus(&focus, app);
    });
    assert_eq!(shortcut_target(&view, cx), Some(history.clone()));
    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    let diff = shortcut_target(&view, cx).expect("focused Details diff");
    assert_ne!(diff, history);
    assert!(cx.update(|window, app| diff.read(app).diff_panel_focus_handle.is_focused(window)));
    cx.simulate_keystrokes("shift-f6");
    cx.run_until_parked();
    assert_eq!(shortcut_target(&view, cx), Some(history));
}

#[gpui::test]
fn show_selects_a_listed_tab_and_reveals_its_pane(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let repository = cx.update(|_window, app| host.active_repository(app).unwrap().unwrap());

    // Not listed in History: nothing happens.
    cx.update(|_window, app| host.show_details_tab(&repository, &id("notes"), app))
        .unwrap();
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(!shows(cx, "panels_notes"));

    click(cx, "repository_view_0");
    click(cx, "details_tab_details");
    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.set_details_collapsed(true, cx);
            view.set_sidebar_collapsed(true, cx);
        })
    });
    test_support::redraw(cx);
    assert!(!shows(cx, "panels_notes"));
    cx.update(|_window, app| {
        host.show_details_tab(&repository, &id("notes"), app)
            .unwrap();
        host.show_panel_tab(&repository, PanelArea::Sidebar, &id("files"), app)
            .unwrap();
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.update(|_window, app| {
        let view = view.read(app);
        !view.details_collapsed && !view.sidebar_collapsed
    }));
    assert!(shows(cx, "panels_notes"));
    assert!(shows(cx, "panels_files"));
    assert_eq!(
        cx.update(|_window, app| host.show_details_tab(&repository, &id("review"), app)),
        Err(HostError::Unsupported),
        "a repository view is not a details tab"
    );
}

#[gpui::test]
fn a_markdown_view_renders_the_source_it_is_given(cx: &mut gpui::TestAppContext) {
    use crate::view::markdown_preview::MarkdownPreviewRowKind as Kind;
    let (view, cx) = open_view(cx);
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let markdown = cx.update(|_window, app| host.create_markdown_view(app).unwrap());
    cx.update(|_window, app| markdown.set_source("# Title\n\nSome *text*.\n\n- one\n- two\n", app));
    let entity = markdown
        .view()
        .downcast::<crate::view::hosted::markdown::MarkdownView>()
        .unwrap();
    let kinds = cx.update(|_window, app| entity.read(app).row_kinds());
    assert!(kinds.contains(&Kind::Heading { level: 1 }), "{kinds:?}");
    assert!(kinds.contains(&Kind::Paragraph));
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| matches!(kind, Kind::ListItem { .. }))
            .count(),
        2
    );

    // Drawn inside an extension's view, at its content's height.
    click(cx, "details_tab_2");
    let drawn = cx
        .debug_bounds("hosted_markdown")
        .expect("the markdown view");
    assert!(drawn.size.height > px(20.0), "{drawn:?}");
}

/// A view can supply either panel's complete content without a special
/// workflow-specific API. A default tab is built even without an opener.
#[gpui::test]
fn panel_policy_applies_to_both_areas_and_restores_host_tabs(cx: &mut gpui::TestAppContext) {
    let (_, cx) = open_view(cx);
    click(cx, "repository_view_1");
    assert!(shows(cx, "panels_facts"));
    assert!(shows(cx, "panels_inspect_files"));
    assert!(!shows(cx, "details_tab_details"));
    assert!(!shows(cx, "sidebar_tab_branches"));
    assert!(!shows(cx, "sidebar_tab_files"));
    click(cx, "repository_view_history");
    assert!(shows(cx, "details_tab_details"));
    assert!(shows(cx, "sidebar_tab_branches"));
    assert!(shows(cx, "sidebar_tab_files"));
}
