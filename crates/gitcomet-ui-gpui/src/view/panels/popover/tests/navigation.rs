use super::*;
use crate::view::nav_timeline::{NavigationRow, VisitId};

/// The list of places is a menu: a header naming the direction, then a row
/// per place with its repository and view on a second line under it, each
/// going to its own place. Either line may be cut short, so the tooltip
/// holds both in full.
#[gpui::test]
fn navigation_menu_lists_each_place_with_its_context(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let rows = [
        NavigationRow {
            entry: VisitId(3),
            label: "#7 · src/app.rs".into(),
            context: "gitcomet · Review".into(),
        },
        NavigationRow {
            entry: VisitId(1),
            label: "Working tree".into(),
            context: "gitcomet · History".into(),
        },
    ];

    for (forward, title) in [(false, "Back to"), (true, "Forward to")] {
        let model = cx
            .update(|_window, app| {
                view.update(app, |this, cx| {
                    this.popover_host.update(cx, |host, cx| {
                        host.context_menu_model(
                            &PopoverKind::NavigationMenu {
                                forward,
                                rows: rows.clone().into(),
                            },
                            cx,
                        )
                    })
                })
            })
            .expect("the navigation list is a menu");

        assert!(matches!(
            model.items.first(),
            Some(ContextMenuItem::Header(header)) if header.as_ref() == title
        ));
        let listed: Vec<_> = model
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| match item {
                ContextMenuItem::Entry {
                    label,
                    shortcut,
                    disabled: false,
                    action,
                    ..
                } => match action.as_ref() {
                    ContextMenuAction::NavigateTo { forward: to, row } if *to == forward => Some((
                        label.clone(),
                        model.entry_details.get(&ix).cloned(),
                        model.entry_tooltips.get(&ix).cloned(),
                        shortcut.clone(),
                        row.clone(),
                    )),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            listed,
            rows.iter()
                .map(|row| (
                    row.label.clone(),
                    Some(row.context.clone()),
                    Some(format!("{}\n{}", row.label, row.context).into()),
                    None,
                    row.clone()
                ))
                .collect::<Vec<_>>()
        );
    }
}
