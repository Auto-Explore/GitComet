use super::*;
use gitcomet_core::merge::{ManualAlignment, ManualAlignmentList};

impl Editing {
    /// The same merge with other lines beside each other.
    fn aligned(&self, alignments: &[ManualAlignment]) -> Self {
        let mut list = ManualAlignmentList::new();
        for alignment in alignments {
            assert!(list.insert(alignment.clone()), "{alignment:?}");
        }
        let (compared, fresh) = self.document.compared_with(list.clone()).unwrap();
        let merge = self
            .document
            .with_changes_of(&compared, &fresh, &self.result);
        let aligned = Self::from(merge);
        assert_eq!(aligned.document.alignments(), &list);
        aligned
    }

    fn lines_beside(
        &self,
        input: MergeInput,
        lines: Range<usize>,
        other: MergeInput,
    ) -> Range<usize> {
        self.document.lines_beside(input, &lines, other)
    }
}

/// Local moved a function up and remote changed it where it was.
fn moved() -> Editing {
    Editing::new(
        "one\ntwo\nthree\nfour\nmoved\nfive\n",
        "moved\none\ntwo\nthree\nfour\nfive\n",
        "one\ntwo\nthree\nfour\nmoved!\nfive\n",
    )
}

#[test]
fn unchanged_lines_are_beside_the_same_ones() {
    use MergeInput::{Base, Local, Remote};
    let editing = moved();
    assert_eq!(editing.lines_beside(Local, 1..3, Base), 0..2);
    assert_eq!(editing.lines_beside(Remote, 1..3, Local), 2..4);
    assert_eq!(editing.lines_beside(Remote, 5..6, Base), 5..6);
    // The line that local added has none beside it.
    assert_eq!(editing.lines_beside(Local, 0..1, Base), 0..0);
    // From an unchanged line to a changed one.
    assert_eq!(editing.lines_beside(Remote, 3..5, Base), 3..5);
    assert_eq!(editing.lines_beside(Remote, 3..5, Local), 4..5);
}

#[test]
fn an_input_without_a_mark_takes_part_with_the_same_lines() {
    let editing = moved();
    // Local has the text of the base, which is somewhere else.
    let marked = [None, Some(0..1), Some(4..5)];
    let alignment = editing.document.alignment_of(&marked);
    assert_eq!(alignment, ManualAlignment::new(4..5, 0..1, 4..5));
    let marked = [Some(4..5), Some(0..1), None];
    let alignment = editing.document.alignment_of(&marked);
    assert_eq!(alignment, ManualAlignment::new(4..5, 0..1, 4..5));
    let marked = [Some(1..2), Some(2..3), Some(3..4)];
    let alignment = editing.document.alignment_of(&marked);
    assert_eq!(alignment, ManualAlignment::new(1..2, 2..3, 3..4));

    // The base has other lines beside the first mark, and the same beside the
    // second.
    let editing = Editing::new("a\nb\nc\n", "a\nB\nc\n", "a\nb\nc\n");
    let marked = [None, Some(1..2), Some(2..3)];
    let alignment = editing.document.alignment_of(&marked);
    assert_eq!(alignment, ManualAlignment::new(2..3, 1..2, 2..3));

    let editing = Editing::with_base(None, "a\nb\n", "b\na\n");
    let alignment = editing
        .document
        .alignment_of(&[None, Some(0..1), Some(1..2)]);
    assert_eq!(alignment, ManualAlignment::two_input(0..1, 1..2));
}

#[test]
fn aligned_lines_are_compared_with_each_other() {
    let editing = moved();
    let aligned = editing.aligned(&[ManualAlignment::new(4..5, 0..1, 4..5)]);
    let of_line = |line: usize| {
        let changes = aligned.document.changes().iter();
        let own = changes.filter(|change| change.local.contains(&line));
        own.cloned().collect::<Vec<_>>()
    };
    let [moved] = &of_line(0)[..] else {
        panic!("{:?}", aligned.document.changes());
    };
    assert!(moved.base.contains(&4) && moved.remote.contains(&4));

    // Without the alignment everything is as it was.
    let back = aligned.aligned(&[]);
    assert_eq!(back.document.changes(), editing.document.changes());
    assert_eq!(back.text(), editing.text());
}

#[test]
fn a_new_alignment_takes_the_place_of_those_in_its_way() {
    let text: String = (0..9).map(|line| format!("{line}\n")).collect();
    let editing = Editing::new(&text, &text, &text);
    let of = |lines: Range<usize>| ManualAlignment::new(lines.clone(), lines.clone(), lines);
    let aligned = editing.aligned(&[of(1..2), of(3..5), of(7..8)]);
    let marked = [Some(4..5), Some(5..7), None];
    let alignments = aligned.document.alignments_with(&marked);
    assert_eq!(
        alignments.iter().cloned().collect::<Vec<_>>(),
        [of(1..2), ManualAlignment::new(4..5, 5..7, 4..5), of(7..8)]
    );
}

/// Two conflicts of three lines each, with other lines around both.
fn two_conflicts() -> Editing {
    let text =
        |side: &str| format!("a\n{side}1\n{side}2\n{side}3\nm\nn\n{side}4\n{side}5\n{side}6\nz\n");
    Editing::new(&text("b"), &text("l"), &text("r"))
}

#[test]
fn another_alignment_leaves_what_was_decided_about_the_first() {
    let editing = two_conflicts();
    let first = editing
        .document
        .alignment_of(&[None, Some(1..2), Some(3..4)]);
    let mut aligned = editing.aligned(std::slice::from_ref(&first));
    let count = aligned.document.changes().len();
    assert!(count > 2);
    for index in 0..count - 1 {
        aligned.act(index, MergeAction::TakeOnly(LOCAL));
    }
    let decided = aligned.text();
    let second = editing
        .document
        .alignment_of(&[None, Some(6..7), Some(8..9)]);
    let both = aligned.aligned(&[first, second]);
    assert!(both.document.changes().len() > count);
    let above = decided.split("m\n").next();
    assert_eq!(both.text().split("m\n").next(), above);
    for index in 0..count - 1 {
        let decision = aligned.document.decision(index);
        assert_eq!(both.document.decision(index), decision);
    }
}

#[test]
fn a_conflict_that_was_split_stays_so_when_others_are_aligned() {
    let mut editing = two_conflicts();
    editing.split(1, MergeInput::Local, 7..8);
    let split = editing.document.changes().to_vec();
    assert_eq!(split.len(), 4);
    let mut aligned = editing;
    for local in [1..2, 2..3] {
        let marked = [None, Some(local), Some(3..4)];
        let alignment = aligned.document.alignment_of(&marked);
        aligned = aligned.aligned(&[alignment]);
        let changes = aligned.document.changes();
        assert_eq!(changes[changes.len() - 3..], split[1..]);
        assert_ne!(changes[0], split[0]);
    }
}

#[test]
fn lines_typed_beside_the_aligned_ones_stay() {
    let mut editing = two_conflicts();
    editing.type_after("a", "\ntyped above");
    editing.type_after("b3\n", "typed below\n");
    assert_eq!(editing.document.undecided().count(), 2);
    let aligned = editing.aligned(&[ManualAlignment::new(1..2, 1..2, 3..4)]);
    let text = aligned.text();
    assert!(text.starts_with("a\ntyped above\n"), "{text}");
    assert!(text.contains("\ntyped below\nm\nn\nb4\n"), "{text}");
}

#[test]
fn aligned_lines_inside_a_conflict_are_decided_on_their_own() {
    let text = |side: &str| format!("a\n{side}1\n{side}2\n{side}3\nz\n");
    let mut editing = Editing::new(&text("b"), &text("l"), &text("r"));
    editing.act(0, MergeAction::TakeOnly(LOCAL));
    let marked = [None, Some(2..3), Some(3..4)];
    let aligned = editing.aligned(&[editing.document.alignment_of(&marked)]);
    let changes = aligned.document.changes().iter();
    let lines: Vec<_> = changes
        .map(|change| MergeInput::ALL.map(|input| change.lines(input).clone()))
        .collect();
    assert_eq!(
        lines,
        [[1..2, 1..2, 1..3], [2..3, 2..3, 3..4], [3..4, 3..4, 4..4]]
    );
    // They are other conflicts, so nobody has decided them.
    assert_eq!(aligned.document.open_conflict_count(), 3);
    assert_eq!(aligned.text(), text("b"));

    // Lines of only one side need no decision.
    let marked = [None, Some(1..2), Some(2..3)];
    let aligned = editing.aligned(&[editing.document.alignment_of(&marked)]);
    use ChangeOrigin::{Conflict, Remote};
    assert_eq!(aligned.origins(), [Remote, Conflict, Conflict]);
    assert_eq!(aligned.text(), "a\nr1\nb1\nb2\nb3\nz\n");
}
