use super::*;
use crate::contributions::{CommandContext, GateDecision};
use gitcomet_ui_kit::gpui::{App, Window};

struct Fixture {
    id: &'static str,
    register: fn(&mut Registrar),
}

impl Extension for Fixture {
    fn id(&self) -> ExtensionId {
        ExtensionId::new(self.id).unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        (self.register)(registrar)
    }
}

fn command(label: &'static str) -> CommandDescriptor {
    CommandDescriptor {
        label: label.into(),
        category: "Example".into(),
        keywords: "".into(),
        requires_repository: false,
        repository_requirement: gitcomet_core::domain::RepositoryRequirement::Repository,
        run: Rc::new(|_: CommandContext, _: &mut Window, _: &mut App| {}),
    }
}

fn commit_box_item() -> CommitBoxItemDescriptor {
    CommitBoxItemDescriptor::new(|_, _, _| unreachable!("registration builds no views"))
}

fn build(fixtures: Vec<Fixture>) -> Result<Registry, Vec<RegistrationError>> {
    let extensions: Vec<Box<dyn Extension>> = fixtures
        .into_iter()
        .map(|fixture| Box::new(fixture) as Box<dyn Extension>)
        .collect();
    Registry::build(extensions)
}

#[test]
fn contributions_keep_registration_order_across_extensions() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.command("first", command("First"))
                    .command("second", command("Second"))
                    .key_binding("secondary-shift-f", "first", None)
                    .menu_item(MenuLocation::Application, "second")
                    .asset("icons/a.svg", b"<svg/>")
                    .commit_box_item("write", commit_box_item());
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.command("first", command("B First"))
                    .repository_entry_gate("gate", Rc::new(|_, _| GateDecision::Allow))
                    .commit_box_item("write", commit_box_item());
            },
        },
    ])
    .expect("valid registrations");
    let items: Vec<String> = registry
        .commit_box_items()
        .iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(items, ["com.example.a/write", "com.example.b/write"]);
    let labels: Vec<&str> = registry
        .commands()
        .iter()
        .map(|(_, command)| command.label.as_ref())
        .collect();
    assert_eq!(labels, ["First", "Second", "B First"]);
    assert_eq!(
        registry.asset("extensions/com.example.a/icons/a.svg"),
        Some(&b"<svg/>"[..])
    );
    assert_eq!(registry.menu_items(MenuLocation::Application).count(), 1);
    assert_eq!(registry.entry_gates().len(), 1);
    assert!(!registry.is_empty());
    assert!(Registry::default().is_empty());
}

#[test]
fn abort_hooks_keep_registration_order_and_a_name_registered_twice_is_rejected() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.abort_hook("stop-work", Rc::new(|_, _| None));
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.abort_hook("stop-work", Rc::new(|_, _| None));
            },
        },
    ])
    .expect("valid registrations");
    let hooks: Vec<String> = registry
        .abort_hooks()
        .iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(
        hooks,
        ["com.example.a/stop-work", "com.example.b/stop-work"]
    );

    let errors = build(vec![Fixture {
        id: "com.example.a",
        register: |r| {
            r.abort_hook("stop-work", Rc::new(|_, _| None))
                .abort_hook("stop-work", Rc::new(|_, _| None));
        },
    }])
    .err()
    .expect("a hook declared twice");
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert_eq!(
        messages,
        ["com.example.a: abort hook com.example.a/stop-work is declared twice"]
    );
}

#[test]
fn duplicates_unknown_commands_and_bad_names_are_rejected_before_install() {
    let errors = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.command("run", command("Run"))
                    .command("run", command("Run again"))
                    .key_binding("secondary-shift-x", "missing", None)
                    .key_binding("a-b", "run", None)
                    .menu_item(MenuLocation::RepositoryTab, "missing")
                    .asset("a.svg", b"")
                    .asset("a.svg", b"")
                    .asset("../escape.svg", b"")
                    .command("Bad Name", command("Bad"))
                    .commit_box_item("write", commit_box_item())
                    .commit_box_item("write", commit_box_item());
            },
        },
        Fixture {
            id: "com.example.a",
            register: |_| {},
        },
    ])
    .err()
    .expect("invalid registrations");
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    for expected in [
        "registered twice",
        "command com.example.a/run is declared twice",
        "commit box item com.example.a/write is declared twice",
        "unknown command com.example.a/missing",
        "does not parse",
        "asset extensions/com.example.a/a.svg is declared twice",
        "must be relative",
        "contribution name \"Bad Name\"",
    ] {
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "missing {expected:?} in {messages:#?}"
        );
    }
}

#[test]
fn malformed_key_contexts_are_aggregated_with_other_registration_errors() {
    let errors = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.command("run", command("Run"))
                    .key_binding("secondary-r", "run", Some("(".into()))
                    .key_binding("a-b", "missing", Some("RepositoryView &&".into()));
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.command("run", command("Run")).key_binding(
                    "secondary-r",
                    "run",
                    Some("RepositoryView >".into()),
                );
            },
        },
    ])
    .err()
    .expect("invalid contexts must prevent keymap installation");
    assert_eq!(
        errors,
        [
            RegistrationError {
                extension: "com.example.a".into(),
                message: "key binding context \"(\" does not parse".into(),
            },
            RegistrationError {
                extension: "com.example.a".into(),
                message: "key binding names unknown command com.example.a/missing".into(),
            },
            RegistrationError {
                extension: "com.example.a".into(),
                message: "key binding \"a-b\" does not parse".into(),
            },
            RegistrationError {
                extension: "com.example.a".into(),
                message: "key binding context \"RepositoryView &&\" does not parse".into(),
            },
            RegistrationError {
                extension: "com.example.b".into(),
                message: "key binding context \"RepositoryView >\" does not parse".into(),
            },
        ]
    );
}

#[test]
fn valid_compound_key_contexts_keep_declaration_and_precedence_order() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.command("run", command("Run"))
                    .key_binding("secondary-r", "run", None)
                    .key_binding(
                        "secondary-r",
                        "run",
                        Some("RepositoryView && (!TextInput || mode == review)".into()),
                    );
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.command("run", command("Run")).key_binding(
                    "secondary-r",
                    "run",
                    Some("Window > RepositoryView".into()),
                );
            },
        },
    ])
    .expect("the GPUI parser accepts compound contexts");
    let declarations: Vec<_> = registry
        .key_bindings()
        .iter()
        .map(|binding| (binding.command.to_string(), binding.context.as_deref()))
        .collect();
    assert_eq!(
        declarations,
        [
            ("com.example.a/run".into(), None),
            (
                "com.example.a/run".into(),
                Some("RepositoryView && (!TextInput || mode == review)"),
            ),
            ("com.example.b/run".into(), Some("Window > RepositoryView"),),
        ]
    );
}

#[test]
fn bar_placement_defaults_and_overrides_are_independent() {
    let registry = build(vec![Fixture {
        id: "com.example.layout",
        register: |registrar| {
            registrar
                .place_bar_item(BuiltinBarItem::Terminal, BarItemLocation::StatusBarEnd)
                .place_bar_item(
                    BuiltinBarItem::DetailsToggle,
                    BarItemLocation::ActionBarStart,
                );
        },
    }])
    .unwrap();
    assert_eq!(
        Registry::default().bar_item_location(BuiltinBarItem::Terminal),
        BarItemLocation::ActionBarEnd
    );
    assert_eq!(
        registry.bar_item_location(BuiltinBarItem::Terminal),
        BarItemLocation::StatusBarEnd
    );
    assert_eq!(
        registry.bar_item_location(BuiltinBarItem::DetailsToggle),
        BarItemLocation::ActionBarStart
    );
    assert_eq!(
        registry.bar_item_location(BuiltinBarItem::Stash),
        BarItemLocation::ActionBarEnd
    );
    assert_eq!(registry.bar_item_locations().len(), 2);
}

#[test]
fn bar_placement_conflicts_are_rejected_with_the_declaring_extension() {
    let errors = build(vec![
        Fixture {
            id: "com.example.a",
            register: |registrar| {
                registrar
                    .place_bar_item(BuiltinBarItem::Terminal, BarItemLocation::StatusBarEnd)
                    .place_bar_item(BuiltinBarItem::Terminal, BarItemLocation::StatusBarStart);
            },
        },
        Fixture {
            id: "com.example.b",
            register: |registrar| {
                registrar.place_bar_item(BuiltinBarItem::Terminal, BarItemLocation::ActionBarEnd);
            },
        },
    ])
    .err()
    .expect("conflicting placements");
    assert_eq!(
        errors,
        [
            RegistrationError {
                extension: "com.example.a".into(),
                message: "bar item Terminal is placed twice".into(),
            },
            RegistrationError {
                extension: "com.example.b".into(),
                message: "bar item Terminal is placed twice".into(),
            },
        ]
    );
}

fn canvas_overlay() -> CanvasOverlayDescriptor {
    CanvasOverlayDescriptor::new(|_, _: &mut Window, _: &mut App| {
        unreachable!("registration never builds a view")
    })
}

#[test]
fn canvas_overlays_keep_order_and_reject_duplicates() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.canvas_overlay("first", canvas_overlay())
                    .canvas_overlay("second", canvas_overlay());
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.canvas_overlay("first", canvas_overlay());
            },
        },
    ])
    .expect("valid registrations");
    let ids: Vec<String> = registry
        .canvas_overlays()
        .iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(
        ids,
        [
            "com.example.a/first",
            "com.example.a/second",
            "com.example.b/first"
        ]
    );

    let errors = build(vec![Fixture {
        id: "com.example.a",
        register: |r| {
            r.canvas_overlay("first", canvas_overlay())
                .canvas_overlay("first", canvas_overlay());
        },
    }])
    .err()
    .expect("a duplicate overlay");
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("canvas overlay com.example.a/first is declared twice")),
        "{messages:#?}"
    );
}

fn tab_decorator() -> crate::RepositoryTabDecorator {
    crate::RepositoryTabDecorator::new(crate::SlotSignal::default(), |_, _| None)
}

#[test]
fn repository_tab_decorators_keep_order_and_reject_duplicates() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.repository_tab_decorator("first", tab_decorator())
                    .repository_tab_decorator("second", tab_decorator().trailing());
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.repository_tab_decorator("first", tab_decorator());
            },
        },
    ])
    .expect("valid registrations");
    let registered: Vec<(String, crate::RepositoryTabEdge)> = registry
        .repository_tab_decorators()
        .iter()
        .map(|(id, decorator)| (id.to_string(), decorator.edge))
        .collect();
    assert_eq!(
        registered,
        [
            (
                "com.example.a/first".to_owned(),
                crate::RepositoryTabEdge::Leading
            ),
            (
                "com.example.a/second".to_owned(),
                crate::RepositoryTabEdge::Trailing
            ),
            (
                "com.example.b/first".to_owned(),
                crate::RepositoryTabEdge::Leading
            )
        ],
        "a decorator marks the leading edge unless it says trailing"
    );

    let errors = build(vec![Fixture {
        id: "com.example.a",
        register: |r| {
            r.repository_tab_decorator("first", tab_decorator())
                .repository_tab_decorator("first", tab_decorator());
        },
    }])
    .err()
    .expect("a duplicate decorator");
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        messages.iter().any(|message| message
            .contains("repository tab decorator com.example.a/first is declared twice")),
        "{messages:#?}"
    );
}

fn history_visit_handler() -> crate::HistoryVisitHandler {
    crate::HistoryVisitHandler::new(|_, _, _: &mut Window, _: &mut App| {
        unreachable!("registration never restores a visit")
    })
}

#[test]
fn history_visit_handlers_keep_order_and_reject_duplicates() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.history_visit_handler("lens", history_visit_handler())
                    .history_visit_handler("notes", history_visit_handler());
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.history_visit_handler("lens", history_visit_handler());
            },
        },
    ])
    .expect("valid registrations");
    let ids: Vec<String> = registry
        .history_visit_handlers()
        .iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(
        ids,
        [
            "com.example.a/lens",
            "com.example.a/notes",
            "com.example.b/lens"
        ]
    );

    let errors = build(vec![Fixture {
        id: "com.example.a",
        register: |r| {
            r.history_visit_handler("lens", history_visit_handler())
                .history_visit_handler("lens", history_visit_handler());
        },
    }])
    .err()
    .expect("a duplicate handler");
    let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        messages.iter().any(|message| {
            message.contains("history visit handler com.example.a/lens is declared twice")
        }),
        "{messages:#?}"
    );
}

#[test]
fn crash_report_action_has_one_owner() {
    let provider = || Fixture {
        id: "com.example.a",
        register: |r| {
            r.crash_report_action("report", Rc::new(|_, _, _| {}));
        },
    };
    assert!(
        build(vec![provider()])
            .ok()
            .unwrap()
            .crash_report_action()
            .is_some()
    );
    assert!(Registry::default().crash_report_action().is_none());
    let errors = build(vec![
        provider(),
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.crash_report_action("report", Rc::new(|_, _, _| {}));
            },
        },
    ])
    .err()
    .expect("competing report actions must be refused");
    assert!(errors.iter().any(|error| {
        error
            .message
            .contains("crash_report_action has more than one provider")
    }));
}

#[test]
fn update_check_has_one_owner() {
    let provider = || Fixture {
        id: "com.example.a",
        register: |r| {
            r.update_check("updates", Rc::new(|_, _, _| {}));
        },
    };
    assert!(
        build(vec![provider()])
            .ok()
            .unwrap()
            .update_check_action()
            .is_some()
    );
    assert!(Registry::default().update_check_action().is_none());
    let errors = build(vec![
        provider(),
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.update_check("updates", Rc::new(|_, _, _| {}));
            },
        },
    ])
    .err()
    .expect("competing update checks must be refused");
    assert!(errors.iter().any(|error| {
        error
            .message
            .contains("update_check has more than one provider")
    }));
}

#[test]
fn git_credential_provider_has_one_owner() {
    use gitcomet_core::auth::provided::GitCredentialAnswer;
    use std::sync::Arc;

    let provider = |id| Fixture {
        id,
        register: |r| {
            r.git_credential_provider("git", Arc::new(|_| GitCredentialAnswer::default()));
        },
    };
    assert!(
        build(vec![provider("com.example.a")])
            .ok()
            .unwrap()
            .git_credential_provider()
            .is_some()
    );
    assert!(Registry::default().git_credential_provider().is_none());
    let errors = build(vec![provider("com.example.a"), provider("com.example.b")])
        .err()
        .expect("competing credential providers must be refused");
    assert!(errors.iter().any(|error| {
        error
            .message
            .contains("git_credential_provider has more than one provider")
    }));
}

#[test]
fn repository_source_has_one_owner() {
    let source = |id| Fixture {
        id,
        register: |r| {
            r.repository_source(
                "repositories",
                crate::RepositorySource::new(crate::SlotSignal::default(), |_, _| {
                    crate::RepositoryListing::new("Remote", crate::RepositoryListingBody::Loading)
                }),
            );
        },
    };
    assert!(
        build(vec![source("com.example.a")])
            .ok()
            .unwrap()
            .repository_source()
            .is_some()
    );
    assert!(Registry::default().repository_source().is_none());
    let errors = build(vec![source("com.example.a"), source("com.example.b")])
        .err()
        .expect("competing repository sources must be refused");
    assert!(errors.iter().any(|error| {
        error
            .message
            .contains("repository_source has more than one provider")
    }));
}

fn ref_menu_item(label: &'static str) -> crate::RefMenuItemDescriptor {
    crate::RefMenuItemDescriptor::new(label, |_, _, _| {})
}

#[test]
fn ref_menu_items_keep_registration_order_and_refuse_duplicates() {
    let registry = build(vec![
        Fixture {
            id: "com.example.a",
            register: |r| {
                r.ref_menu_item("review", ref_menu_item("Review"));
            },
        },
        Fixture {
            id: "com.example.b",
            register: |r| {
                r.ref_menu_item("review", ref_menu_item("Review").with_icon("icons/b.svg"));
            },
        },
    ])
    .expect("valid registrations");
    let items: Vec<(String, &str, Option<&str>)> = registry
        .ref_menu_items()
        .iter()
        .map(|(id, item)| (id.to_string(), item.label.as_ref(), item.icon.as_deref()))
        .collect();
    assert_eq!(
        items,
        [
            ("com.example.a/review".to_string(), "Review", None),
            (
                "com.example.b/review".to_string(),
                "Review",
                Some("icons/b.svg")
            ),
        ]
    );

    let errors = build(vec![Fixture {
        id: "com.example.a",
        register: |r| {
            r.ref_menu_item("review", ref_menu_item("Review"))
                .ref_menu_item("review", ref_menu_item("Review again"));
        },
    }])
    .err()
    .expect("a duplicate entry");
    assert_eq!(
        errors[0].to_string(),
        "com.example.a: ref menu item com.example.a/review is declared twice"
    );
}

#[test]
fn ref_menu_targets_name_a_revision_git_resolves() {
    use crate::RefMenuTarget;
    let local = RefMenuTarget::LocalBranch {
        name: "feature/x".into(),
    };
    let remote = RefMenuTarget::RemoteBranch {
        remote: "origin".into(),
        branch: "main".into(),
    };
    let commit = RefMenuTarget::Commit {
        id: gitcomet_core::domain::CommitId("0123456789abcdef".into()),
    };
    assert_eq!(local.revision(), "feature/x");
    assert_eq!(remote.revision(), "origin/main");
    assert_eq!(commit.revision(), "0123456789abcdef");
}
