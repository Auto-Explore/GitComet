use super::*;
use gitcomet_core::domain::{Commit, CommitId, CommitParentIds};

fn commit(author: &str) -> Commit {
    Commit {
        id: CommitId("deadbeefdeadbeef".into()),
        parent_ids: CommitParentIds::new(),
        summary: "msg".into(),
        author: author.into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    }
}

fn labels(rows: &AuthorRows) -> Vec<String> {
    rows.targets.iter().map(target_label).collect()
}

/// The rows as the dropdown actually renders them for `query` — narrowing
/// and match-position ordering both belong to `PickerPrompt`.
fn rendered_labels(rows: &AuthorRows, query: &str) -> Vec<String> {
    components::picker_prompt_layout(&rows.items, query)
        .item_indices
        .iter()
        .map(|&ix| target_label(&rows.targets[ix]))
        .collect()
}

fn target_label(target: &Option<HistoryAuthorFilter>) -> String {
    match target {
        None => ALL_AUTHORS_LABEL.to_owned(),
        Some(HistoryAuthorFilter::Name(name)) => name.clone(),
        Some(HistoryAuthorFilter::Email(email)) => format!("{ONLY_MINE_LABEL} {email}"),
    }
}

fn by_name(name: &str) -> HistoryAuthorFilter {
    HistoryAuthorFilter::Name(name.to_owned())
}

fn by_email(email: &str) -> HistoryAuthorFilter {
    HistoryAuthorFilter::Email(email.to_owned())
}

#[test]
fn author_suggestions_are_deduplicated_case_insensitively_and_sorted() {
    let authors = collect_author_suggestions(&[
        commit("Bob"),
        commit("Alice"),
        commit("alice"),
        commit("  Bob  "),
        commit(""),
        commit("   "),
    ]);

    assert_eq!(authors, vec!["Alice", "Bob"]);
}

#[test]
fn all_authors_is_first_and_marked_when_no_filter_is_active() {
    let authors: Vec<SharedString> = vec!["Alice".into(), "Bob".into()];
    let rows = rows(&authors, None, None);

    assert_eq!(labels(&rows), vec!["All authors", "Alice", "Bob"]);
    assert_eq!(rows.marked_index, Some(0));
    assert_eq!(rows.targets[0], None);
    assert_eq!(rows.targets[1], Some(by_name("Alice")));
}

/// Dedup, ordering and the active-filter mark all fold ASCII only — the rule
/// the backend's own matcher uses. A Unicode fold in any one of the three
/// would disagree with the other two: names that show as separate rows would
/// sort as if they were the same, and the row for the active filter would go
/// unmarked.
#[test]
fn non_ascii_names_are_folded_the_same_way_at_every_step() {
    let authors = collect_author_suggestions(&[
        commit("Zoe"),
        commit("Éric"),
        commit("éric"),
        commit("ÉRIC"),
    ]);

    // "Éric" and "ÉRIC" differ only in ASCII letters, so they collapse; the
    // two accents stay distinct, because nothing downstream — the backend
    // matcher least of all — would treat them as the same person.
    assert_eq!(authors, vec!["Zoe", "Éric", "éric"]);

    let rows = rows(&authors, None, Some(&by_name("éric")));
    assert_eq!(
        rows.marked_index,
        Some(3),
        "the row for the active filter has to be the one that is marked"
    );
}

#[test]
fn active_filter_is_marked_case_insensitively() {
    let authors: Vec<SharedString> = vec!["Alice".into(), "Bob".into()];
    let rows = rows(&authors, None, Some(&by_name("alice")));

    assert_eq!(rows.marked_index, Some(1));
}

#[test]
fn query_narrows_rendered_rows_case_insensitively() {
    let authors: Vec<SharedString> = vec!["Alice".into(), "Bob".into(), "boberta".into()];
    let rows = rows(&authors, None, None);

    assert_eq!(rendered_labels(&rows, "BO"), vec!["Bob", "boberta"]);
}

/// Every author is offered, however many there are — the list is
/// virtualized, so a long one costs no more to render than a short one.
#[test]
fn every_matching_author_gets_a_row() {
    let authors: Vec<SharedString> = (0..5_000)
        .map(|ix| SharedString::from(format!("author {ix:04}")))
        .collect();
    let rows = rows(&authors, None, None);

    // "All authors" rides along on top of the full list.
    assert_eq!(rows.items.len(), 5_001);
    assert_eq!(rows.targets.len(), 5_001);
    assert_eq!(rows.targets.last(), Some(&Some(by_name("author 4999"))));
}

/// Navigation walks the rendered order, which `PickerPrompt` re-sorts by
/// match position once a query is present.
#[test]
fn nav_order_follows_the_rendered_order() {
    let authors: Vec<SharedString> = vec!["Zoe Bar".into(), "Bar Zoe".into()];
    let rows = rows(&authors, None, None);

    // "Bar Zoe" matches at offset 0, so it renders above "Zoe Bar";
    // "All authors" does not match and drops out entirely.
    assert_eq!(rendered_labels(&rows, "bar"), vec!["Bar Zoe", "Zoe Bar"]);
}

/// The row sets the address, and typing a name does not find it.
#[test]
fn only_my_commits_follows_all_authors_when_the_email_is_known() {
    let authors: Vec<SharedString> = vec!["Alice".into()];
    let rows = rows(&authors, Some("alice@example.com"), None);

    assert_eq!(
        labels(&rows),
        ["All authors", "Only my commits alice@example.com", "Alice"]
    );
    assert_eq!(rows.marked_index, Some(0));
    assert_eq!(rendered_labels(&rows, "alice"), ["Alice"]);
    assert_eq!(
        rendered_labels(&rows, "my com"),
        ["Only my commits alice@example.com"]
    );
}

#[test]
fn only_the_users_own_address_marks_only_my_commits() {
    let authors: Vec<SharedString> = vec!["dev@example.com".into()];
    for (current, marked) in [
        (by_email("DEV@example.com"), Some(1)),
        (by_email("old@example.com"), None),
        // Someone's name can look like an address.
        (by_name("dev@example.com"), Some(2)),
    ] {
        let rows = rows(&authors, Some("dev@example.com"), Some(&current));
        assert_eq!(rows.marked_index, marked, "{current:?}");
    }
}
