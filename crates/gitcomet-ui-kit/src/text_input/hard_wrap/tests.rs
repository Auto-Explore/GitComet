use super::*;

const TAB: usize = 4;

fn blank(line_before: &str, typed: &str, column: usize) -> Option<Range<usize>> {
    typed_line_break(line_before, typed, column, TAB).map(|line_break| line_break.blank)
}

#[test]
fn a_line_within_the_column_does_not_break() {
    assert_eq!(blank("hello", "x", 10), None);
}

#[test]
fn typing_past_the_column_breaks_at_the_last_blank() {
    assert_eq!(blank("aaaa bbbb", "c", 9), Some(4..5));
}

#[test]
fn existing_text_past_the_column_is_not_reflowed() {
    assert_eq!(blank("aa bb cc dd", "e", 7), Some(8..9));
}

#[test]
fn ranges_are_bytes_and_columns_are_characters() {
    assert_eq!(blank("aé bbbb", "c", 7), Some(3..4));
    assert_eq!(blank("aé bbbb", "c", 8), None);
}

#[test]
fn a_run_of_blanks_is_replaced_whole() {
    assert_eq!(blank("aaaa   bbbb", "c", 9), Some(4..7));
}

#[test]
fn typing_a_blank_never_breaks() {
    assert_eq!(blank("aaaa bbbbb", " ", 9), None);
}

#[test]
fn a_line_without_blanks_is_left_alone() {
    assert_eq!(blank("aaaaaaaaaa", "b", 5), None);
}

#[test]
fn leading_indentation_is_not_a_break_point() {
    assert_eq!(blank("    aaaaaaaa", "b", 6), None);
}

#[test]
fn typed_text_with_a_line_break_does_not_wrap() {
    assert_eq!(blank("aaaa bbbb", "c\nd", 9), None);
}

#[test]
fn tabs_count_to_the_next_tab_stop() {
    assert_eq!(blank("\taa bb", "c", 8), Some(3..4));
    assert_eq!(blank("\taa bb", "c", 10), None);
}

#[test]
fn the_new_line_keeps_the_line_indentation() {
    let line_break = typed_line_break("  aaaa bbbb", "c", 9, TAB).unwrap();
    assert_eq!(line_break.blank, 6..7);
    assert_eq!(line_break.indent, 0..2);
}
