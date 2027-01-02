use super::*;
use gitcomet_extension_api::*;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use std::cell::Cell;
use std::rc::Rc;

struct Deploys {
    clicks: Rc<Cell<usize>>,
    double_clicks: Rc<Cell<usize>>,
    plain_clicks: Rc<Cell<usize>>,
}

impl Extension for Deploys {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.deploys").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let clicks = self.clicks.clone();
        let double_clicks = self.double_clicks.clone();
        let plain_clicks = self.plain_clicks.clone();
        r.sidebar_provider(
            "deploys",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let clicks = clicks.clone();
                let double_clicks = double_clicks.clone();
                let plain_clicks = plain_clicks.clone();
                let preview = SidebarRow::new(
                    "preview",
                    "preview",
                    HostedAction::new("Open", move |_| clicks.set(clicks.get() + 1)),
                )
                .with_trailing(SidebarSpan::text("live", SidebarTone::Success))
                .with_tooltip("Preview deploy")
                .with_secondary_action(HostedAction::new("Redeploy", move |_| {
                    double_clicks.set(double_clicks.get() + 1)
                }))
                .with_detail(
                    SidebarLine::new()
                        .with(SidebarSpan::text("main", SidebarTone::Secondary))
                        .with(SidebarSpan::time(
                            std::time::SystemTime::now() - std::time::Duration::from_secs(120),
                        )),
                );
                let plain_clicks = plain_clicks.clone();
                let plain = SidebarRow::new(
                    "plain",
                    "plain",
                    HostedAction::new("Open", move |_| plain_clicks.set(plain_clicks.get() + 1)),
                );
                vec![
                    SidebarSectionRows::new("deploys", "Deploys", vec![preview, plain])
                        .with_placement(SidebarPlacement::Before(BuiltinSection::LocalBranches)),
                ]
            }),
        );
    }
}

/// A contributed row with a detail is one line: the detail is a note after
/// the label, its time ends the row in the short form built-in rows use.
#[gpui::test]
fn contributed_rows_draw_one_line_and_run_their_click_actions(cx: &mut gpui::TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let double_clicks = Rc::new(Cell::new(0));
    let plain_clicks = Rc::new(Cell::new(0));
    cx.update(|cx| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(Deploys {
                clicks: clicks.clone(),
                double_clicks: double_clicks.clone(),
                plain_clicks: plain_clicks.clone(),
            })])
            .unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|w, cx| GitCometView::new(store, events, None, w, cx));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/extension-sidebar".into(),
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
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            test_support::push_test_state(view, state, cx)
        });
        extension_host::window_opened(&view, cx);
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    let header = cx
        .debug_bounds("sidebar_contribution_header_0")
        .expect("the placed section's header");
    let detailed = cx
        .debug_bounds("sidebar_contribution_0_0")
        .expect("the row with a detail");
    let label = cx
        .debug_bounds("sidebar_contribution_0_0_label")
        .expect("its label");
    let detail = cx
        .debug_bounds("sidebar_contribution_0_0_detail")
        .expect("its detail as a note");
    let live = cx
        .debug_bounds("sidebar_contribution_0_0_spans")
        .expect("its trailing span");
    let time = cx
        .debug_bounds("sidebar_contribution_0_0_time")
        .expect("its time at the row's end");
    let one_line = cx
        .debug_bounds("sidebar_contribution_0_1")
        .expect("the one-line row");
    let local_ix = cx.update(|_, app| {
        let pane = view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .iter()
                .position(|row| {
                    matches!(
                        row,
                        BranchSidebarRow::SectionHeader {
                            section: crate::view::branch_sidebar::BranchSection::Local,
                            ..
                        }
                    )
                })
                .expect("the local branches header")
        })
    });
    let local = cx
        .debug_bounds(format!("sidebar_section_title_{local_ix}").leak())
        .expect("the local header's title");
    assert!(header.bottom() <= detailed.top());
    assert_eq!(one_line.top(), detailed.bottom());
    assert_eq!(detailed.size.height, one_line.size.height);
    // Label, note, status and time left to right on the row's one line.
    for (left, right) in [(label, detail), (detail, live), (live, time)] {
        assert!(left.right() <= right.left(), "{left:?} before {right:?}");
    }
    for part in [label, detail, live, time] {
        assert!(detailed.top() <= part.top() && part.bottom() <= detailed.bottom());
    }
    // "2m", in a test font where every glyph is one width, half of "live".
    assert_eq!(time.size.width * 2.0, live.size.width);
    assert_eq!(detailed.right() - time.right(), px(12.0));
    assert!(
        one_line.bottom() <= local.top(),
        "placed before the local branches"
    );

    // A double click is a click, then a second press with a click count of
    // two: the first runs the action, the second the secondary one, and a
    // third press runs neither.
    let press = |cx: &mut VisualTestContext, at: gpui::Point<Pixels>, count: usize| {
        cx.simulate_event(MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    for count in 1..=3 {
        press(cx, detailed.center(), count);
    }
    assert_eq!((clicks.get(), double_clicks.get()), (1, 1));

    // A row without a secondary action runs its action once for a double
    // click.
    press(cx, one_line.center(), 1);
    press(cx, one_line.center(), 2);
    assert_eq!(plain_clicks.get(), 1);
}

struct Decorations {
    replaced_clicks: Rc<Cell<usize>>,
}

impl Extension for Decorations {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.decorations").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let clicks = self.replaced_clicks.clone();
        r.sidebar_decorator(
            "review",
            SidebarDecorator::new(SlotSignal::default(), move |_, _| {
                let clicks = clicks.clone();
                SidebarOverrides::new()
                    .with_branch(
                        BranchRowKey::Local("feature".into()),
                        BranchRowOverride::Replace(Box::new(SidebarLineRow::new(
                            "pr-42",
                            "PR #42",
                            HostedAction::new("Open", move |_| clicks.set(clicks.get() + 1)),
                        ))),
                    )
                    .with_branch(
                        BranchRowKey::Local("main".into()),
                        BranchRowOverride::Decorate(
                            BranchRowPatch::new()
                                .with_trailing(SidebarSpan::text("merged", SidebarTone::Success)),
                        ),
                    )
                    .with_row(
                        BuiltinRowKey::Tag("v1".into()),
                        SidebarRowOverride::Decorate(
                            SidebarRowPatch::new()
                                .with_trailing(SidebarSpan::text("beta", SidebarTone::Accent))
                                .with_detail(
                                    SidebarLine::new()
                                        .with(SidebarSpan::text("shipped", SidebarTone::Secondary)),
                                ),
                        ),
                    )
            }),
        );
    }
}

/// A window on a repository with branches `main` and `feature`, tag `v1`
/// and one linked worktree, its worktrees and tags open, running
/// `extensions`.
fn open_decorated(
    cx: &mut gpui::TestAppContext,
    extensions: Vec<Box<dyn Extension>>,
) -> (
    gpui::Entity<GitCometView>,
    &mut VisualTestContext,
    gpui::Entity<crate::view::panes::SidebarPaneView>,
) {
    cx.update(|cx| super::super::extension_host::install(Registry::build(extensions).unwrap(), cx));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|w, cx| GitCometView::new(store, events, None, w, cx));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/extension-decorations".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(
        ["main", "feature"]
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
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: LINKED_WORKTREE.into(),
        head: Some(CommitId("a".into())),
        branch: Some("feature".into()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
        name: "v1".into(),
        target: CommitId("a".into()),
        created: None,
    }]));
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    });
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            test_support::push_test_state(view, state, cx)
        });
        extension_host::window_opened(&view, cx);
        let open_tags = crate::view::branch_sidebar::expanded_default_section_storage_key(
            crate::view::branch_sidebar::tags_section_storage_key(),
        )
        .unwrap();
        pane.update(cx, |pane, _| {
            pane.set_collapsed_keys_for_test(&[&open_tags])
        });
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    cx.run_until_parked();
    test_support::redraw(cx);
    (view, cx, pane)
}

const LINKED_WORKTREE: &str = "/tmp/extension-decorations-linked";

#[gpui::test]
fn decorators_replace_and_decorate_built_in_rows(cx: &mut gpui::TestAppContext) {
    let replaced_clicks = Rc::new(Cell::new(0));
    let (_view, cx, pane) = open_decorated(
        cx,
        vec![Box::new(Decorations {
            replaced_clicks: replaced_clicks.clone(),
        })],
    );

    let (rows, keys) = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            let p = pane.branch_sidebar_presentation_cached().unwrap();
            (p.rows, p.row_keys)
        })
    });
    let branch_ix = |name: &str| {
        rows.iter()
            .position(|row| matches!(row, BranchSidebarRow::Branch { name: candidate, .. } if candidate.as_ref() == name))
            .unwrap_or_else(|| panic!("no branch {name}"))
    };
    let feature = branch_ix("feature");
    assert!(
        keys[feature].contains("feature"),
        "a replaced row keeps its key: {}",
        keys[feature]
    );
    let replaced = cx
        .debug_bounds(format!("sidebar_replaced_{feature}").leak())
        .expect("the replacement in the branch's place");
    let branch_spans = cx
        .debug_bounds(format!("branch_extension_spans_{}", branch_ix("main")).leak())
        .expect("the decorated branch's spans");

    let tag = rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
        .expect("the tag row");
    let tag_row = cx
        .debug_bounds(format!("tag_sidebar_row_{tag}").leak())
        .unwrap();
    let label = cx.debug_bounds(format!("tag_label_{tag}").leak()).unwrap();
    let detail = cx
        .debug_bounds(format!("tag_extension_detail_{tag}").leak())
        .expect("the extension's detail as a note");
    let tag_spans = cx
        .debug_bounds(format!("tag_extension_spans_{tag}").leak())
        .expect("the tag's spans");
    // One line: the note after the name, the spans after it.
    assert_eq!(tag_row.size.height, replaced.size.height);
    assert!(label.right() <= detail.left() && detail.right() <= tag_spans.left());
    for part in [detail, tag_spans] {
        assert!(tag_row.top() <= part.top() && part.bottom() <= tag_row.bottom());
    }
    assert_eq!(
        tag_spans.size.height, branch_spans.size.height,
        "extension spans share one size on every row kind"
    );

    cx.simulate_click(replaced.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(replaced_clicks.get(), 1);
    assert!(
        cx.update(|_, app| pane.read(app).selected_branch().is_none()),
        "the branch's own click does not run"
    );
}

/// Changes the same branch, section and worktree as every other `Layer`.
struct Layer {
    id: &'static str,
    clicks: Rc<Cell<usize>>,
}

impl Extension for Layer {
    fn id(&self) -> ExtensionId {
        ExtensionId::new(self.id).unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let clicks = self.clicks.clone();
        let label = self.id;
        r.sidebar_decorator(
            "layer",
            SidebarDecorator::new(SlotSignal::default(), move |_, _| {
                let clicks = clicks.clone();
                let noop = || HostedAction::new("Open", |_| {});
                SidebarOverrides::new()
                    .with_branch(
                        BranchRowKey::Local("feature".into()),
                        BranchRowOverride::Replace(Box::new(SidebarLineRow::new(
                            label,
                            label,
                            HostedAction::new("Open", move |_| clicks.set(clicks.get() + 1)),
                        ))),
                    )
                    .with_section(
                        BuiltinSection::Tags,
                        SectionOverride::Replace(Box::new(
                            SidebarSectionRows::new(
                                label,
                                label,
                                vec![SidebarRow::new("row", "row", noop())],
                            )
                            .with_empty_caption("No entries"),
                        )),
                    )
                    .with_row(
                        BuiltinRowKey::Worktree(LINKED_WORKTREE.into()),
                        SidebarRowOverride::Decorate(SidebarRowPatch::new().with_detail(
                            SidebarLine::new().with(SidebarSpan::text(label, SidebarTone::Success)),
                        )),
                    )
            }),
        );
    }
}

#[gpui::test]
fn the_later_decorator_wins_a_row_and_a_section(cx: &mut gpui::TestAppContext) {
    let first = Rc::new(Cell::new(0));
    let second = Rc::new(Cell::new(0));
    let (_view, cx, pane) = open_decorated(
        cx,
        vec![
            Box::new(Layer {
                id: "com.example.first",
                clicks: first.clone(),
            }),
            Box::new(Layer {
                id: "com.example.second",
                clicks: second.clone(),
            }),
        ],
    );
    let rows = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached().unwrap().rows
        })
    });
    let titles: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            BranchSidebarRow::ContributionHeader { title, .. } => Some(title.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        ["com.example.second"],
        "the first replacement is never drawn"
    );
    let settings = cx.update(|_, app| pane.read(app).contributed_hideable_sections());
    assert_eq!(settings.len(), 1, "only the final section is hideable");
    assert_eq!(settings[0].title.as_ref(), "com.example.second");

    let feature = rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::Branch { name, .. } if name.as_ref() == "feature"))
        .unwrap();
    let replaced = cx
        .debug_bounds(format!("sidebar_replaced_{feature}").leak())
        .unwrap();
    cx.simulate_click(replaced.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!((first.get(), second.get()), (0, 1));
}

#[gpui::test]
fn two_decorators_decorating_a_worktree_both_show(cx: &mut gpui::TestAppContext) {
    let (_view, cx, pane) = open_decorated(
        cx,
        vec![
            Box::new(Layer {
                id: "com.example.first",
                clicks: Rc::default(),
            }),
            Box::new(Layer {
                id: "com.example.second",
                clicks: Rc::default(),
            }),
        ],
    );
    let overrides = cx.update(|_, app| pane.read(app).sidebar_overrides().unwrap());
    let Some(SidebarRowOverride::Decorate(patch)) = overrides
        .rows
        .get(&BuiltinRowKey::Worktree(LINKED_WORKTREE.into()))
    else {
        panic!("the worktree row is decorated");
    };
    let labels: Vec<_> = patch
        .detail
        .iter()
        .flat_map(|detail| &detail.spans)
        .map(|span| match span {
            SidebarSpan::Text { text, .. } => text.to_string(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(labels, ["com.example.first", "com.example.second"]);
}

#[gpui::test]
fn a_worktree_decoration_is_a_note_on_the_rows_one_line(cx: &mut gpui::TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let (_view, cx, pane) = open_decorated(
        cx,
        vec![Box::new(Layer {
            id: "com.example.only",
            clicks,
        })],
    );
    let ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .iter()
                .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
                .unwrap()
        })
    });
    let name = cx
        .debug_bounds(format!("worktree_path_label_{ix}").leak())
        .unwrap();
    let time = cx
        .debug_bounds(format!("worktree_activity_{ix}").leak())
        .unwrap();
    let extension = cx
        .debug_bounds(format!("worktree_extension_detail_{ix}").leak())
        .expect("the extension's detail as a note after the name");
    assert!(extension.size.width > px(0.0));
    // After the name and before the time, and on their line, not under it.
    assert!(name.right() <= extension.left() && extension.right() <= time.left());
    assert!(extension.top() < time.bottom() && time.top() < extension.bottom());
}

/// A section with a button and a menu on its row, and a decorator adding to
/// the worktree menu.
struct Tools {
    row_clicks: Rc<Cell<usize>>,
    button_clicks: Rc<Cell<usize>>,
}

impl Extension for Tools {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.tools").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let row_clicks = self.row_clicks.clone();
        let button_clicks = self.button_clicks.clone();
        r.sidebar_provider(
            "tools",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let row_clicks = row_clicks.clone();
                let button_clicks = button_clicks.clone();
                vec![
                    SidebarSectionRows::new(
                        "tools",
                        "Tools",
                        vec![
                            SidebarRow::new(
                                "agent",
                                "agent",
                                HostedAction::new("Open", move |_| {
                                    row_clicks.set(row_clicks.get() + 1)
                                }),
                            )
                            .with_trailing(SidebarSpan::button(
                                "icons/copy.svg",
                                "Copy",
                                HostedAction::new("Copy", move |_| {
                                    button_clicks.set(button_clicks.get() + 1)
                                }),
                            ))
                            .with_menu(|_| {
                                vec![HostedMenuItem::action(HostedAction::new("Stop", |_| {}))]
                            }),
                        ],
                    )
                    .with_placement(SidebarPlacement::Before(BuiltinSection::LocalBranches)),
                ]
            }),
        );
        r.sidebar_decorator(
            "worktree-menu",
            SidebarDecorator::new(SlotSignal::default(), |_, _| SidebarOverrides::new())
                .with_row_menu(|_, key, _| match key {
                    BuiltinRowKey::Worktree(_) => vec![HostedMenuItem::action(HostedAction::new(
                        "Review worktree",
                        |_| {},
                    ))],
                    _ => Vec::new(),
                }),
        );
    }
}

#[gpui::test]
fn row_buttons_menus_and_decorator_menus_reach_their_rows(cx: &mut gpui::TestAppContext) {
    let row_clicks = Rc::new(Cell::new(0));
    let button_clicks = Rc::new(Cell::new(0));
    let (view, cx, pane) = open_decorated(
        cx,
        vec![Box::new(Tools {
            row_clicks: row_clicks.clone(),
            button_clicks: button_clicks.clone(),
        })],
    );
    let button = cx
        .debug_bounds("sidebar_contribution_0_0_spans_button_0")
        .expect("the row's button");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        (row_clicks.get(), button_clicks.get()),
        (0, 1),
        "the button's click is its own"
    );

    let right_click = |cx: &mut VisualTestContext, at: gpui::Point<Pixels>| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.close_popover(cx));
        });
        cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        test_support::redraw(cx);
    };
    let row = cx.debug_bounds("sidebar_contribution_0_0").unwrap();
    assert!(cx.debug_bounds("sidebar_contribution_0_0_open").is_none());
    right_click(cx, row.center());
    assert!(
        cx.update(|_, app| matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::Hosted { menu: true, .. })
        )),
        "the row's own menu"
    );
    assert!(
        cx.debug_bounds("sidebar_contribution_0_0_open").is_some(),
        "the row draws open while its menu is"
    );

    let worktree = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .iter()
                .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
                .unwrap()
        })
    });
    let at = cx
        .debug_bounds(format!("worktree_row_1_{worktree}").leak())
        .unwrap()
        .center();
    right_click(cx, at);
    let labels = cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.open_menu_labels_for_test(cx))
    });
    assert!(
        labels
            .windows(2)
            .any(|pair| pair == ["Review worktree", "Remove worktree"]),
        "the worktree's own menu, then the decorator's entry above Remove worktree: {labels:?}"
    );
}

/// A section of sessions after the worktrees that its extension can take
/// away again, as one does when its feature is switched off.
struct Sessions {
    signal: SlotSignal,
    shown: Rc<Cell<bool>>,
}

impl Extension for Sessions {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.sessions").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let shown = self.shown.clone();
        r.sidebar_provider(
            "sessions",
            SidebarProvider::new(self.signal.clone(), move |_, _| {
                if !shown.get() {
                    return Vec::new();
                }
                let row =
                    |id: &'static str| SidebarRow::new(id, id, HostedAction::new("Open", |_| {}));
                vec![
                    SidebarSectionRows::new(
                        "sessions",
                        "Sessions",
                        vec![row("first"), row("second")],
                    )
                    .with_icon("icons/terminal.svg")
                    .with_placement(SidebarPlacement::After(BuiltinSection::Worktrees))
                    .with_group(
                        SidebarGroup::new("stopped", "1 stopped", vec![row("third")])
                            .collapsed_by_default(),
                    ),
                ]
            }),
        );
    }
}

#[gpui::test]
fn a_contributed_section_opens_from_its_icon_in_the_collapsed_rail(cx: &mut gpui::TestAppContext) {
    let signal = SlotSignal::default();
    let shown = Rc::new(Cell::new(true));
    cx.update(|cx| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(Sessions {
                signal: signal.clone(),
                shown: shown.clone(),
            })])
            .unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.open_view(|w, cx| GitCometView::new(store, events, None, w, cx));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/extension-rail".into(),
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
    // Collapsed before the repository arrives: the expanded sidebar never
    // draws, so only the rail can have asked the extension for its section.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            test_support::push_test_state(view, state, cx)
        });
        extension_host::window_opened(&view, cx);
    });
    cx.run_until_parked();
    finish_pane_transitions(cx, &view);

    let icon = cx
        .debug_bounds("collapsed_sidebar_icon_contribution_0")
        .expect("the contributed section's icon in the rail");
    let worktrees = cx
        .debug_bounds("collapsed_sidebar_icon_worktrees")
        .expect("the worktrees icon");
    let local = cx
        .debug_bounds("collapsed_sidebar_icon_local")
        .expect("the local branches icon");
    assert!(
        worktrees.bottom() <= icon.top() && icon.bottom() <= local.top(),
        "placed after the worktrees, as in the list"
    );

    cx.simulate_click(icon.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    finish_pane_transitions(cx, &view);
    let panel = cx
        .debug_bounds("collapsed_sidebar_popover")
        .expect("the section's popover");
    for row in ["sidebar_contribution_0_0", "sidebar_contribution_0_1"] {
        let bounds = cx.debug_bounds(row).expect("the section's row");
        assert!(panel.contains(&bounds.center()), "{row} is in the popover");
    }
    assert!(
        cx.debug_bounds("sidebar_contribution_group_2").is_some(),
        "its folded group follows its rows"
    );
    assert!(
        cx.debug_bounds("sidebar_contribution_header_0").is_none(),
        "the popover's own title stands in for the section's header"
    );
    assert!(
        cx.debug_bounds("collapsed_popover_section_menu").is_some(),
        "a contributed section's menu holds Hide, as the built-in sections' do"
    );
    cx.update(|_, app| {
        assert_eq!(
            view.read(app)
                .sidebar_pane
                .read(app)
                .collapsed_section_title(&CollapsedSidebarSection::Contributed(
                    "section:extension:com.example.sessions/sessions/sessions".into()
                ))
                .as_ref(),
            "Sessions"
        );
    });

    // The extension takes its section away: the icon goes and so does the
    // popover that showed it.
    shown.set(false);
    signal.bump();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.invalidate_extension_slot(Slot::Sidebar, cx)
        })
    });
    cx.run_until_parked();
    finish_pane_transitions(cx, &view);
    assert!(
        cx.debug_bounds("collapsed_sidebar_icon_contribution_0")
            .is_none(),
        "no section, no icon"
    );
    cx.update(|_, app| assert!(view.read(app).sidebar_collapsed_popover.is_none()));
    assert!(
        cx.debug_bounds("collapsed_sidebar_icon_worktrees")
            .is_some()
    );

    // And brings it back.
    shown.set(true);
    signal.bump();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.invalidate_extension_slot(Slot::Sidebar, cx)
        })
    });
    cx.run_until_parked();
    finish_pane_transitions(cx, &view);
    assert!(
        cx.debug_bounds("collapsed_sidebar_icon_contribution_0")
            .is_some()
    );
}

/// Agent sessions as a coding-agent extension lists them: a status leading
/// the detail, the stop time in it, a copy button and a menu.
struct Agents {
    clicks: Rc<Cell<usize>>,
}

impl Extension for Agents {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.agents").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let clicks = self.clicks.clone();
        r.sidebar_provider(
            "agents",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let text = |text: &str| SidebarSpan::text(text.to_owned(), SidebarTone::Secondary);
                let menu =
                    |_: &App| vec![HostedMenuItem::action(HostedAction::new("Stop", |_| {}))];
                let clicks = clicks.clone();
                let stopped = SidebarRow::new(
                    "stopped",
                    "stopped",
                    HostedAction::new("Open", move |_| clicks.set(clicks.get() + 1)),
                )
                .with_detail(
                    SidebarLine::new()
                        .with(text("Stopped"))
                        .with(SidebarSpan::time(
                            std::time::SystemTime::now() - std::time::Duration::from_secs(3_600),
                        ))
                        .with(text("· Claude Code")),
                )
                .with_trailing(SidebarSpan::button(
                    "icons/copy.svg",
                    "Copy",
                    HostedAction::new("Copy", |_| {}),
                ))
                .with_menu(menu);
                let running =
                    SidebarRow::new("running", "running", HostedAction::new("Open", |_| {}))
                        .with_detail(SidebarLine::new().with(text("Running")))
                        .with_menu(menu);
                vec![
                    SidebarSectionRows::new("agents", "Agents", vec![stopped, running])
                        .with_placement(SidebarPlacement::Before(BuiltinSection::LocalBranches)),
                ]
            }),
        );
    }
}

/// A contributed row's time ends it where built-in rows' times do, and the
/// "⋮" for its menu takes its place while the pointer is on the row; a row
/// with a menu and no time shows the "⋮" on hover alone.
#[gpui::test]
fn a_contributed_rows_time_gives_way_to_its_menu_button_on_hover(cx: &mut gpui::TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let (view, cx, _pane) = open_decorated(
        cx,
        vec![Box::new(Agents {
            clicks: clicks.clone(),
        })],
    );
    let row = cx.debug_bounds("sidebar_contribution_0_0").unwrap();
    let time = cx
        .debug_bounds("sidebar_contribution_0_0_time")
        .expect("the stop time ends the row");
    let note = cx
        .debug_bounds("sidebar_contribution_0_0_detail")
        .expect("the rest of the detail is a note");
    let button = cx
        .debug_bounds("sidebar_contribution_0_0_spans_button_0")
        .expect("the copy button");
    assert!(note.right() <= button.left() && button.right() <= time.left());
    assert_eq!(row.right() - time.right(), px(12.0));
    // "1h", in a test font where every glyph is one width: two glyphs to the
    // other row's seven of "Running".
    let running_text = cx
        .debug_bounds("sidebar_contribution_0_1_detail_text_0")
        .expect("the other row's status, as text in its note");
    let glyphs = running_text.size.width / 7.0;
    assert!(
        (time.size.width - glyphs * 2.0).abs() < px(1.0),
        "two glyphs: {time:?} beside {running_text:?}"
    );
    assert!(
        cx.debug_bounds("sidebar_contribution_0_1_time").is_none(),
        "a row without a time span has none"
    );

    let modifiers = gpui::Modifiers::default();
    let press = |cx: &mut VisualTestContext, at: gpui::Point<Pixels>| {
        cx.simulate_mouse_down(at, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
        cx.run_until_parked();
        test_support::redraw(cx);
    };

    // On the row, the "⋮" takes the time's place and opens the row's menu.
    cx.simulate_mouse_move(row.center(), None, modifiers);
    test_support::redraw(cx);
    assert_eq!(
        cx.debug_bounds("sidebar_contribution_0_0_time"),
        None,
        "the time hides under the button"
    );
    let actions = cx
        .debug_bounds("sidebar_contribution_0_0_time_actions")
        .expect("the \"⋮\"");
    assert!(
        button.right() <= actions.left(),
        "the \"⋮\" {actions:?} reaches over the copy button {button:?}"
    );
    press(cx, time.center());
    assert_eq!(clicks.get(), 0, "the button's press is its own");
    assert!(
        cx.update(|_, app| matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::Hosted { menu: true, .. })
        )),
        "the row's menu"
    );
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });

    // The row without a time gets the button on hover too, at the same edge.
    let running = cx.debug_bounds("sidebar_contribution_0_1").unwrap();
    cx.simulate_mouse_move(running.center(), None, modifiers);
    test_support::redraw(cx);
    let at = gpui::point(time.center().x, running.center().y);
    press(cx, at);
    assert!(
        cx.update(|_, app| matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::Hosted { menu: true, .. })
        )),
        "the timeless row's menu"
    );
}
