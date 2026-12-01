use super::*;
#[test]
fn history_author_initials_keep_graphemes_and_case_expansions() {
    for (name, initials) in [
        ("", "?"),
        ("Élodie 李", "É李"),
        ("E\u{301}lodie 山田", "E\u{301}山"),
        ("ßeta", "SSE"),
        ("Ada Lovelace", "AL"),
    ] {
        let author = HistoryAuthorVm::new(name.into());
        assert_eq!(author.initials.as_ref(), initials);
    }
}
