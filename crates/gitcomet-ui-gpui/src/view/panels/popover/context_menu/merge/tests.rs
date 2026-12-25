use super::*;
use MergeSide::{Local, Remote};
use gitcomet_core::merge::{MergeOptions, build_merge_plan_with_optional_base};
use rustc_hash::FxHashMap;

/// A line only the remote side changed, and one both sides did.
fn merge(base: Option<&str>) -> (MergeDocument, String) {
    let plan = build_merge_plan_with_optional_base(
        base,
        "zero\nsame\nlocal\nend\n",
        "changed\nsame\nremote\nend\n",
        &MergeOptions::default(),
    );
    MergeDocument::from_plan(&plan, &FxHashMap::default(), plan.line_ending)
}

/// The label of each entry, whether it is checked, and what it does unless it
/// is off.
fn entries(items: &[ContextMenuItem]) -> Vec<(&str, bool, Option<&ContextMenuAction>)> {
    let mut entries = Vec::new();
    for item in items {
        if let ContextMenuItem::Entry {
            label,
            icon,
            disabled_reason,
            action,
            ..
        } = item
        {
            entries.push((
                label.as_ref(),
                icon.as_deref() == Some("icons/check.svg"),
                disabled_reason.is_none().then_some(action.as_ref()),
            ));
        }
    }
    entries
}

fn checked(document: &MergeDocument, index: usize) -> Vec<String> {
    let items = decisions(document, index, None).expect("the change is there");
    let checked = entries(&items).into_iter().filter(|entry| entry.1);
    checked.map(|(label, ..)| label.to_string()).collect()
}

/// Decide a change, and keep the text in step.
fn decide(document: &mut MergeDocument, text: &mut String, index: usize, action: MergeAction) {
    let rope = crate::kit::rope::Rope::from(text.as_str());
    if let Some(edit) = document.decide(index, action, &rope) {
        text.replace_range(edit.range, &edit.text);
    }
}

#[test]
fn a_conflict_checks_what_was_used_for_it() {
    let (mut document, mut text) = merge(Some("zero\nsame\nbase\nend\n"));
    let conflict = document.next_open_conflict(None).expect("one conflict");
    let items = decisions(&document, conflict, None).unwrap();
    assert!(
        matches!(&items[0], ContextMenuItem::Header(title) if title.as_ref() == "Conflict 1 of 1")
    );
    let labels: Vec<_> = entries(&items).iter().map(|entry| entry.0).collect();
    assert_eq!(
        labels,
        [
            "Use Base",
            "Use Local",
            "Use Remote",
            "Merge both edits",
            "Use both, Local first",
            "Use both, Remote first",
            "Unresolve"
        ]
    );
    assert_eq!(checked(&document, conflict), [""; 0], "nothing is decided");

    for (action, label) in [
        (MergeAction::TakeBase, "Use Base"),
        (MergeAction::TakeOnly(Local), "Use Local"),
        (MergeAction::TakeOnly(Remote), "Use Remote"),
        (
            MergeAction::TakeBoth { first: Local },
            "Use both, Local first",
        ),
        (
            MergeAction::TakeBoth { first: Remote },
            "Use both, Remote first",
        ),
    ] {
        decide(&mut document, &mut text, conflict, action);
        assert_eq!(checked(&document, conflict), [label], "{text}");
    }
    let written = MergeAction::Write {
        text: "typed\n".into(),
        rule: None,
    };
    decide(&mut document, &mut text, conflict, written);
    assert_eq!(checked(&document, conflict), [""; 0], "typed by hand");
}

#[test]
fn a_change_of_one_side_checks_every_entry_that_says_the_same() {
    let (mut document, mut text) = merge(Some("zero\nsame\nbase\nend\n"));
    let items = decisions(&document, 0, None).unwrap();
    assert!(
        matches!(&items[0], ContextMenuItem::Header(title) if title.as_ref() == "Change 1 of 2")
    );
    let has_both = entries(&items)
        .iter()
        .any(|entry| entry.0.starts_with("Use both"));
    assert!(!has_both, "the other side says what the base says");
    assert_eq!(checked(&document, 0), ["Use Remote"]);
    decide(&mut document, &mut text, 0, MergeAction::TakeBase);
    assert!(text.starts_with("zero\n"), "{text}");
    assert_eq!(checked(&document, 0), ["Use Base", "Use Local"]);
}

#[test]
fn both_edits_can_be_merged_when_they_allow_it() {
    let (mut document, mut text) = merge(Some("zero\nsame\nbase\nend\n"));
    let conflict = document.next_open_conflict(None).expect("a conflict");
    let merged = MergeAction::Write {
        text: "both\n".to_string(),
        rule: Some(gitcomet_core::conflict_session::AutosolveRule::WordsMerged),
    };
    let entry = "Merge both edits";
    let checked = |document: &MergeDocument| {
        let items = decisions(document, conflict, Some(&merged)).unwrap();
        let entries = entries(&items);
        let own = entries.into_iter().find(|(label, ..)| *label == entry);
        own.map(|(_, is_checked, action)| (is_checked, action.is_some()))
    };
    assert_eq!(checked(&document), Some((false, true)));
    decide(&mut document, &mut text, conflict, merged.clone());
    assert_eq!(text, "changed\nsame\nboth\nend\n");
    assert_eq!(checked(&document), Some((true, true)));
}

#[test]
fn what_cannot_be_done_is_off() {
    let (document, _) = merge(None);
    let conflict = document.next_open_conflict(None).expect("a conflict");
    let items = decisions(&document, conflict, None).unwrap();
    let off: Vec<_> = entries(&items)
        .into_iter()
        .filter(|entry| entry.2.is_none())
        .map(|entry| entry.0)
        .collect();
    assert_eq!(off, ["Use Base", "Merge both edits", "Unresolve"]);

    let labels = |items: &[ContextMenuItem]| {
        let is_on = |entry: &(&str, bool, Option<&ContextMenuAction>)| entry.2.is_some();
        entries(items)
            .iter()
            .map(|entry| (entry.0.to_string(), is_on(entry)))
            .collect::<Vec<_>>()
    };
    let named = |entries: &[(&str, bool)]| {
        entries
            .iter()
            .map(|(label, is_on)| (label.to_string(), *is_on))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&clipboard(Pane::Result, None)),
        named(&[("Copy", false), ("Cut", false), ("Paste", true)])
    );
    assert_eq!(
        labels(&clipboard(Pane::Result, Some("text".into()))),
        named(&[("Copy", true), ("Cut", true), ("Paste", true)])
    );
    assert_eq!(
        labels(&clipboard(Pane::Local, Some("text".into()))),
        named(&[("Copy", true)]),
        "a side is not for editing"
    );
}
