use super::*;

fn parts(summary: &str, body: &str) -> CommitMessageParts {
    CommitMessageParts {
        summary: summary.to_string(),
        body: body.to_string(),
    }
}

#[test]
fn split_handles_conventional_message() {
    assert_eq!(
        split("Fix parser\n\nHandle CRLF endings\n"),
        parts("Fix parser", "Handle CRLF endings\n")
    );
}

#[test]
fn split_keeps_single_line_wrap_out_of_summary() {
    assert_eq!(
        split("Fix parser\nhandle CRLF"),
        parts("Fix parser", "handle CRLF")
    );
}

#[test]
fn split_without_newline() {
    assert_eq!(split("Only a summary"), parts("Only a summary", ""));
}

#[test]
fn join_separates_body_with_one_blank_line() {
    assert_eq!(
        join(&parts("Fix parser", "Handle CRLF endings")),
        "Fix parser\n\nHandle CRLF endings"
    );
}

#[test]
fn join_without_body_is_the_summary() {
    assert_eq!(join(&parts("Fix parser", "")), "Fix parser");
}

#[test]
fn join_keeps_a_body_without_summary_below_the_blank_line() {
    assert_eq!(join(&parts("", "Body only")), "\n\nBody only");
}

#[test]
fn split_then_join_inserts_the_missing_blank_line() {
    assert_eq!(
        join(&split("Fix parser\nhandle CRLF")),
        "Fix parser\n\nhandle CRLF"
    );
}

#[test]
fn split_then_join_round_trips_a_conventional_message() {
    let message = "Fix parser\n\nHandle CRLF endings\n\nSigned-off-by: A <a@example.com>";
    assert_eq!(join(&split(message)), message);
}
