//! What reads like a conflict in the result.

use super::*;
use gitcomet_core::conflict_session::text_has_conflict_markers;

fn marks_a_conflict(text: &str) -> bool {
    let lines = MarkerLines::of(&Rope::from(text), MarkerSize::default());
    assert_eq!(
        lines.mark_a_conflict(),
        text_has_conflict_markers(text),
        "{text:?}"
    );
    lines.mark_a_conflict()
}

#[test]
fn markers_are_found_wherever_the_text_is_cut() {
    let conflict = "<<<<<<< a\nlocal\n=======\nremote\n>>>>>>> b\n";
    // The rope keeps its text in pieces, and a marker may start in any of them.
    for before in 0..300 {
        let above = format!("{}\n", "x".repeat(before));
        assert!(
            marks_a_conflict(&format!("{above}{conflict}z\n")),
            "{before}"
        );
        assert!(
            !marks_a_conflict(&format!("{above} {conflict}")),
            "{before}"
        );
        // A heading in Markdown looks like the marker in the middle.
        let heading = format!("{above}<<<<<<< a\ntitle\n=======\n");
        assert!(!marks_a_conflict(&heading), "{before}");
    }
    assert!(!marks_a_conflict(""));
}

#[test]
fn only_a_conflict_with_all_of_its_markers_counts() {
    for text in [
        "a\r\n<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> branch\r\n",
        "<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> branch\n",
        "let shifted = value <<<<<<< 2;\n<<<<<<< HEAD\n=======\n>>>>>>> branch\n",
        "<<<<<<< HEAD\nours\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch",
    ] {
        assert!(marks_a_conflict(text), "{text}");
    }
    for text in [
        "a\nb\n",
        "<<<<<<< HEAD\nours\n",
        "<<<<<<< HEAD\nours\n>>>>>>> branch\n",
        "=======\n>>>>>>> branch\n<<<<<<< HEAD\nours\n",
        "let shifted = value <<<<<<< 2;\n=======\n>>>>>>> branch\n",
        "Markdown heading\n=======\nbody\n",
    ] {
        assert!(!marks_a_conflict(text), "{text}");
    }
}
