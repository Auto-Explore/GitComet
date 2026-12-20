use super::*;

#[test]
fn queries_reject_what_git_would_misread() {
    let query = |term: &str| CommitSearchQuery::new(term);
    assert_eq!(query("fix").validate(), Ok(()));
    assert_eq!(query("  ").validate(), Err(CommitSearchQueryError::Empty));
    assert_eq!(
        query("a\nb").validate(),
        Err(CommitSearchQueryError::MultipleLines)
    );
    assert_eq!(
        query(&"x".repeat(MAX_TERM_BYTES + 1)).validate(),
        Err(CommitSearchQueryError::TooLong)
    );
    assert_eq!(query(&"x".repeat(MAX_TERM_BYTES)).validate(), Ok(()));
    let mut dated = query("fix");
    dated.since = Some(100);
    dated.until = Some(100);
    assert_eq!(
        dated.validate(),
        Err(CommitSearchQueryError::EndBeforeStart)
    );
}

#[test]
fn hash_like_terms_are_short_hex() {
    assert!(CommitSearchQuery::new("a1b2").is_hash_like());
    assert!(CommitSearchQuery::new(" DEADBEEF ").is_hash_like());
    assert!(!CommitSearchQuery::new("fix bug").is_hash_like());
    assert!(!CommitSearchQuery::new("g123").is_hash_like());
    assert!(!CommitSearchQuery::new("a".repeat(65)).is_hash_like());
}

#[test]
fn log_records_keep_multi_line_bodies() {
    let output = "aaa\x001700000000\x00Ada\x00Fix parser\n\nLonger body\nwith lines\n\x00\
                  \nbbb\x001600000000\x00Grace Hopper\x00Add feature\n\x00";
    let hits = parse_log_records(output);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id.0.as_ref(), "aaa");
    assert_eq!(hits[0].time, 1_700_000_000);
    assert_eq!(hits[0].author, "Ada");
    assert_eq!(hits[0].summary, "Fix parser");
    assert_eq!(hits[0].message, "Fix parser\n\nLonger body\nwith lines");
    assert_eq!(hits[1].id.0.as_ref(), "bbb");
    assert_eq!(hits[1].author, "Grace Hopper");
    assert!(parse_log_records("").is_empty());
}

#[test]
fn hash_terms_match_prefixes_or_message_text() {
    let hit = |id: &str, message: &str| CommitSearchHit {
        id: CommitId(id.into()),
        time: 0,
        author: String::new(),
        summary: message.into(),
        message: message.into(),
    };
    let hits = vec![
        hit("abc123", "one"),
        hit("def456", "mentions ABC in text"),
        hit("fff000", "other"),
    ];
    let kept = filter_hash_like(hits, "AbC");
    assert_eq!(kept.len(), 2);
}

#[test]
fn pages_say_whether_more_matched() {
    let hits: Vec<_> = (0..3)
        .map(|n| CommitSearchHit {
            id: CommitId(n.to_string().into()),
            time: n,
            author: String::new(),
            summary: String::new(),
            message: String::new(),
        })
        .collect();
    let page = into_page(hits.clone(), 2);
    assert_eq!(page.hits.len(), 2);
    assert!(page.more);
    assert!(!into_page(hits, 3).more);
}

#[test]
fn name_status_lists_each_file() {
    let files = parse_name_status("M\0src/lib.rs\0A\0new file.txt\0R100\0old\0new\0");
    assert_eq!(
        files,
        [
            CommitSearchFile {
                status: 'M',
                path: "src/lib.rs".into()
            },
            CommitSearchFile {
                status: 'A',
                path: "new file.txt".into()
            },
            CommitSearchFile {
                status: 'R',
                path: "new".into()
            },
        ]
    );
}
