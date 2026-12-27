//! Conflicts that a rule resolves once somebody asks for it.

use super::*;

impl Editing {
    /// Resolve every conflict that `rule` can resolve, and say which ones.
    fn apply(&mut self, simple: &SimpleMerges, rule: SimpleRule) -> Vec<usize> {
        let actions: Vec<_> = simple
            .actions(rule, &self.document)
            .map(|(index, action)| (index, action.clone()))
            .collect();
        let indices = actions.iter().map(|(index, _)| *index).collect();
        if let Some(edit) = self.document.decide_all(actions, &self.result) {
            self.result.replace(edit.range, &edit.text);
        }
        self.check();
        indices
    }
}

const BASE: &str = "\
start
fetch(url, 3)
one
delay = 1
two
  spaced
three
- old
end
";
const OURS: &str = "\
start
fetch(link, 3)
one
delay = 2
two
    spaced
three
- mine
- old
end
";
const THEIRS: &str = "\
start
fetch(url, 5)
one
delay = 3
two
\tspaced
three
- yours
- old
end
";

#[test]
fn each_rule_resolves_its_own_conflicts() {
    let mut editing = Editing::new(BASE, OURS, THEIRS);
    assert_eq!(editing.document.open_conflict_count(), 4);
    let simple = SimpleMerges::find(&editing.document);
    assert_eq!(editing.apply(&simple, SimpleRule::Words), [0]);
    assert_eq!(editing.change_text(0), "fetch(link, 5)\n");
    assert_eq!(editing.apply(&simple, SimpleRule::Whitespace), [2]);
    assert_eq!(editing.change_text(2), "    spaced\n");
    assert_eq!(editing.sides(2), (SideState::Applied, SideState::Ignored));
    assert_eq!(editing.apply(&simple, SimpleRule::List), [3]);
    assert!(
        editing
            .text()
            .ends_with("three\n- mine\n- yours\n- old\nend\n")
    );
    // Two values for the same word are for somebody to choose from.
    assert_eq!(editing.document.next_open_conflict(None), Some(1));
    assert_eq!(editing.document.open_conflict_count(), 1);

    let rules = [0, 2, 3].map(|index| editing.document.decision(index).unwrap().rule);
    assert_eq!(
        rules,
        [
            AutosolveRule::WordsMerged,
            AutosolveRule::WhitespaceOnly,
            AutosolveRule::ListsMerged
        ]
        .map(Some)
    );
    // Whatever is decided, the rules say the same about the inputs.
    assert!(simple.is_about(&editing.document));
    for rule in SimpleRule::ALL {
        assert!(editing.apply(&simple, rule).is_empty());
    }
    editing.act(0, MergeAction::Undo(REMOTE));
    assert_eq!(editing.change_text(0), "fetch(url, 3)\n");
    assert_eq!(editing.apply(&simple, SimpleRule::Words), [0]);
    let restarted = Editing::new(BASE, OURS, THEIRS);
    assert!(!simple.is_about(&restarted.document));
}

#[test]
fn a_conflict_that_is_half_decided_is_left_alone() {
    let mut editing = Editing::new(BASE, OURS, THEIRS);
    let simple = SimpleMerges::find(&editing.document);
    editing.act(0, MergeAction::Take(LOCAL));
    editing.act(2, MergeAction::Ignore(LOCAL));
    for rule in [SimpleRule::Words, SimpleRule::Whitespace] {
        assert!(editing.apply(&simple, rule).is_empty(), "{rule:?}");
    }
    // It can still be asked for by itself.
    let action = simple.action(SimpleRule::Words, 0).unwrap().clone();
    editing.act(0, action);
    assert_eq!(editing.change_text(0), "fetch(link, 5)\n");
    assert_eq!(simple.action(SimpleRule::Words, 1), None);
}

#[test]
fn a_change_of_one_side_is_not_simple() {
    let editing = Editing::new("a b\n\n- old\n", "x b\n\n- old\n", "a b\n\n- old\n- new\n");
    assert_eq!(editing.document.changes().len(), 2);
    let simple = SimpleMerges::find(&editing.document);
    for rule in SimpleRule::ALL {
        assert_eq!([0, 1].map(|index| simple.action(rule, index)), [None, None]);
    }
}

#[test]
fn a_merged_text_has_the_line_ends_of_the_file() {
    let windows = |text: &str| text.replace('\n', "\r\n");
    let mut editing = Editing::new(&windows(BASE), &windows(OURS), &windows(THEIRS));
    let simple = SimpleMerges::find(&editing.document);
    for rule in SimpleRule::ALL {
        editing.apply(&simple, rule);
    }
    assert_eq!(editing.change_text(0), "fetch(link, 5)\r\n");
    assert!(!editing.text().replace("\r\n", "").contains(['\r', '\n']));

    // The last line of the file ends as the sides have it.
    for (local, remote, merged) in [
        ("x b c", "a b z", "x b z"),
        ("x b c\n", "a b z\n", "x b z\n"),
        ("x b c", "a b z\n", "x b z\n"),
    ] {
        let mut editing = Editing::new("a b c", local, remote);
        let simple = SimpleMerges::find(&editing.document);
        assert_eq!(editing.apply(&simple, SimpleRule::Words), [0]);
        assert_eq!(editing.text(), merged);
    }
    let mut editing = Editing::new("- old", "- old\n- mine", "- old\n- yours");
    let simple = SimpleMerges::find(&editing.document);
    assert_eq!(editing.apply(&simple, SimpleRule::List), [0]);
    assert_eq!(editing.text(), "- old\n- mine\n- yours");
}

#[test]
fn without_a_base_only_whitespace_is_simple() {
    let mut editing = Editing::with_base(None, "a\n  b\nc\nd e\n", "a\n\tb\nc\nd f\n");
    assert_eq!(editing.document.open_conflict_count(), 2);
    let simple = SimpleMerges::find(&editing.document);
    assert!(editing.apply(&simple, SimpleRule::Words).is_empty());
    assert_eq!(editing.apply(&simple, SimpleRule::Whitespace), [0]);
    assert!(editing.apply(&simple, SimpleRule::List).is_empty());
    assert_eq!(editing.document.open_conflict_count(), 1);
}

/// Without a base nobody knows that Remote removed what Local has.
#[test]
fn a_line_that_one_side_removed_does_not_come_back_without_a_base() {
    for (base, local, remote) in [
        ("a\nold\nb\n", "a\nnew\nb\n", "a\nb\n"),
        ("a\nold\nb\n", "a\nb\n", "a\nnew\nb\n"),
        ("- a\n- old\n- b\n", "- a\n- new\n- b\n", "- a\n- b\n"),
        ("- a\n- old\n", "- a\n", "- a\n- new\n- other\n"),
    ] {
        for base in [None, Some(base)] {
            let mut editing = Editing::with_base(base, local, remote);
            let simple = SimpleMerges::find(&editing.document);
            for rule in SimpleRule::ALL {
                assert!(editing.apply(&simple, rule).is_empty(), "{rule:?} {base:?}");
            }
            assert_eq!(
                editing.document.open_conflict_count(),
                1,
                "{base:?} {local:?}"
            );
        }
    }
}
