use super::*;
use gitcomet_core::text_search::TextSearchOptions;

fn tree_entries(paths: &[(&str, FileEntryKind)]) -> Vec<FileEntry> {
    paths
        .iter()
        .map(|(path, kind)| {
            let path = PathBuf::from(path);
            FileEntry {
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                depth: path.components().count() - 1,
                path: Arc::new(path),
                kind: *kind,
                ignored: false,
            }
        })
        .collect()
}

/// `(path, is_expanded)` of each row, in order.
fn shown(rows: &[FileBrowserVisibleRow], entries: &[FileEntry]) -> Vec<(String, bool)> {
    rows.iter()
        .map(|row| match row {
            FileBrowserVisibleRow::Entry {
                entry_index,
                is_expanded,
                ..
            } => (
                entries[*entry_index].path.to_string_lossy().into_owned(),
                *is_expanded,
            ),
            _ => panic!("tree rows hold entries only"),
        })
        .collect()
}

fn sample_tree() -> Vec<FileEntry> {
    use FileEntryKind::{Directory, File};
    tree_entries(&[
        ("docs", Directory),
        ("docs/readme.md", File),
        ("src", Directory),
        ("src/app", Directory),
        ("src/app/main.rs", File),
        ("src/app/util.rs", File),
        ("src/lib.rs", File),
        ("top.rs", File),
    ])
}

#[test]
fn search_rows_keep_each_match_under_the_directories_that_lead_to_it() {
    let entries = sample_tree();
    let rows = |query: &str| {
        let matchers = super::super::file_search_matchers(query, TextSearchOptions::default());
        shown(&search_tree_rows(&entries, &matchers), &entries)
    };
    let row = |path: &str, is_expanded: bool| (path.to_owned(), is_expanded);

    assert_eq!(
        rows("main"),
        [
            row("src", true),
            row("src/app", true),
            row("src/app/main.rs", false)
        ]
    );
    assert_eq!(
        rows(".rs"),
        [
            row("src", true),
            row("src/app", true),
            row("src/app/main.rs", false),
            row("src/app/util.rs", false),
            row("src/lib.rs", false),
            row("top.rs", false),
        ]
    );
    assert_eq!(rows("no such file"), []);
}

#[test]
fn search_keeps_a_parent_replaced_by_a_file_during_the_listing() {
    use FileEntryKind::{Directory, File};
    let entries = tree_entries(&[
        ("src", Directory),
        ("src/other", Directory),
        ("src/other/lib.rs", File),
        ("src/app", File),
        ("src/app/main.rs", File),
        ("src/util.rs", File),
    ]);
    let matchers = super::super::file_search_matchers("main", TextSearchOptions::default());
    assert_eq!(
        shown(&search_tree_rows(&entries, &matchers), &entries),
        [
            ("src".to_owned(), true),
            ("src/app".to_owned(), false),
            ("src/app/main.rs".to_owned(), false),
        ]
    );
}

#[test]
fn unfiltered_rows_skip_what_a_collapsed_directory_holds() {
    let entries = sample_tree();
    let rows = |expanded: &[&str]| {
        let expanded = expanded
            .iter()
            .map(|path| Arc::new(PathBuf::from(path)))
            .collect();
        shown(&expanded_tree_rows(&entries, &expanded), &entries)
    };
    let row = |path: &str, is_expanded: bool| (path.to_owned(), is_expanded);

    assert_eq!(
        rows(&[]),
        [row("docs", false), row("src", false), row("top.rs", false)]
    );
    assert_eq!(
        rows(&["src", "docs"]),
        [
            row("docs", true),
            row("docs/readme.md", false),
            row("src", true),
            row("src/app", false),
            row("src/lib.rs", false),
            row("top.rs", false),
        ]
    );
    // An expanded directory inside a collapsed one stays hidden.
    assert_eq!(
        rows(&["src/app"]),
        [row("docs", false), row("src", false), row("top.rs", false)]
    );
}
