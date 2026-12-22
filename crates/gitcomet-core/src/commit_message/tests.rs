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

#[test]
fn template_placeholders_follow_the_branch() {
    for (template, branch, expected) in [
        ("{ticket}: ", Some("feat/ABC-123-thing"), "ABC-123: "),
        ("{ticket}: ", Some("fix/4711"), "4711: "),
        ("{ticket}: ", Some("4711-ABC-12-and-XY-3"), "ABC-12: "),
        ("{ticket}: ", Some("feature/ABC-123_login"), "ABC-123: "),
        ("{ticket}: ", Some("aino_ABC-123"), "ABC-123: "),
        ("{ticket}: ", Some("fix_4711_login"), "4711: "),
        ("{ticket}: fix", Some("sha256sum"), "fix"),
        // One digit is a version, not a ticket.
        ("{ticket}: fix", Some("release/2"), "fix"),
        ("[{ticket}] fix", Some("main"), "[] fix"),
        ("{ticket} fix", Some("main"), "fix"),
        ("{ticket}:fix", Some("main"), ":fix"),
        ("{branch}: {ticket}", Some("a/B-1"), "a/B-1: B-1"),
        ("{branch}: {ticket}: fix", None, "fix"),
        // Values are not expanded again.
        ("{branch}", Some("{ticket}-B-1"), "{ticket}-B-1"),
        ("{other} {", Some("main"), "{other} {"),
        ("ä{ticket}ö", Some("B-1"), "äB-1ö"),
    ] {
        assert_eq!(
            expand_template(template, branch),
            expected,
            "{template:?} on {branch:?}"
        );
    }
}

#[test]
fn template_reads_as_the_editor_shows_it() {
    assert_eq!(
        expand_template("Subject\r\nWhy:\r\n\r\nHow:\r\n", Some("main")),
        "Subject\n\nWhy:\n\nHow:\n"
    );
}

#[test]
fn an_untouched_template_is_nothing_written() {
    use MessageInBox::*;
    let template = Some("ABC-1: \n\nWhy:\n");
    for (message, template, expected) in [
        ("", template, Blank),
        (" \n", template, Blank),
        ("ABC-1: \n\nWhy:\n", template, UntouchedTemplate),
        ("ABC-1: \n\nWhy:", template, UntouchedTemplate),
        ("ABC-1: fix\n\nWhy:\n", template, Written),
        ("ABC-1: \n\nWhy:\n", None, Written),
        ("", Some(" "), Blank),
    ] {
        assert_eq!(MessageInBox::of(message, template), expected, "{message:?}");
    }
}
