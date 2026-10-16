use super::*;

fn options(match_case: bool, whole_word: bool, regex: bool) -> TextSearchOptions {
    TextSearchOptions {
        match_case,
        whole_word,
        regex,
    }
}

#[test]
fn default_search_is_case_insensitive_substring() {
    let matchers = file_search_matchers("Read", options(false, false, false));
    assert!(file_search_matches(&matchers, "src/reader.rs"));
    assert!(file_search_matches(&matchers, "README.md"));
    assert!(!file_search_matches(&matchers, "src/writer.rs"));
}

#[test]
fn match_case_narrows_matches() {
    let matchers = file_search_matchers("READ", options(true, false, false));
    assert!(file_search_matches(&matchers, "README.md"));
    assert!(!file_search_matches(&matchers, "src/reader.rs"));
}

#[test]
fn whole_word_requires_boundaries() {
    let matchers = file_search_matchers("read", options(false, true, false));
    assert!(file_search_matches(&matchers, "src/read.rs"));
    assert!(!file_search_matches(&matchers, "src/reader.rs"));
}

#[test]
fn regex_mode_matches_patterns_and_reports_errors() {
    let matchers = file_search_matchers(r"re.d\.rs$", options(false, false, true));
    assert!(file_search_matches(&matchers, "src/read.rs"));
    assert!(!file_search_matches(&matchers, "src/read.rs.bak"));

    let broken = file_search_matchers("re(", options(false, false, true));
    assert!(broken[0].regex_error().is_some());
    assert!(!file_search_matches(&broken, "src/re(.rs"));
}

#[test]
fn each_query_line_is_an_alternative() {
    let matchers = file_search_matchers("reader\nwriter\n\n", options(false, false, false));
    assert_eq!(matchers.len(), 2);
    assert!(file_search_matches(&matchers, "src/reader.rs"));
    assert!(file_search_matches(&matchers, "src/writer.rs"));
    assert!(!file_search_matches(&matchers, "src/printer.rs"));
}

#[test]
fn highlight_ranges_are_sorted_and_merged() {
    let matchers = file_search_matchers("read\neader", options(false, false, false));
    let ranges = file_search_highlight_ranges(&matchers, "reader.rs");
    assert_eq!(ranges, vec![0..6]);

    let matchers = file_search_matchers("r", options(false, false, false));
    let ranges = file_search_highlight_ranges(&matchers, "reader.rs");
    assert_eq!(ranges, vec![0..1, 5..6, 7..8]);
}

#[gpui::test]
fn filtered_tree_keeps_ancestors_across_matching_sibling_subtrees(cx: &mut gpui::TestAppContext) {
    use crate::view::test_support::TestBackend;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = super::long_list_tests::file_fixture(0);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.file_browser.search_query = "match".into();
    repo.file_browser.entries = Loadable::Ready(Arc::new(
        [
            ("src", FileEntryKind::Directory),
            ("src/left", FileEntryKind::Directory),
            ("src/left/deep", FileEntryKind::Directory),
            ("src/left/deep/match.rs", FileEntryKind::File),
            ("src/left/match.rs", FileEntryKind::File),
            ("src/right", FileEntryKind::Directory),
            ("src/right/deep", FileEntryKind::Directory),
            ("src/right/deep/match.rs", FileEntryKind::File),
            ("src/right/other.rs", FileEntryKind::File),
            ("root-match.rs", FileEntryKind::File),
        ]
        .into_iter()
        .map(|(path, kind)| FileEntry {
            name: path.rsplit('/').next().unwrap().into(),
            path: Arc::new(path.into()),
            kind,
            depth: path.matches('/').count(),
            ignored: false,
        })
        .collect(),
    ));
    cx.update(|_, app| {
        let pane = view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, _| {
            pane.state = state;
            let repo = pane.active_repo().unwrap();
            let rows = pane.compute_file_browser_visible_rows(repo, Vec::new());
            let Loadable::Ready(entries) = &repo.file_browser.entries else {
                panic!("file entries must be ready");
            };
            let paths: Vec<_> = rows
                .iter()
                .map(|row| entries[row.entry_index().unwrap()].path.to_str().unwrap())
                .collect();
            assert_eq!(
                paths,
                [
                    "src",
                    "src/left",
                    "src/left/deep",
                    "src/left/deep/match.rs",
                    "src/left/match.rs",
                    "src/right",
                    "src/right/deep",
                    "src/right/deep/match.rs",
                    "root-match.rs",
                ]
            );
        });
    });
}
