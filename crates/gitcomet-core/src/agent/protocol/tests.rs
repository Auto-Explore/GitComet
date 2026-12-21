use super::*;
use crate::domain::{DiffArea, FileStatusKind, LineStats, SubmoduleChanges};
use std::sync::Arc;

#[test]
fn packaging_smoke_vectors_match_the_current_codec() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!("smoke.json")).unwrap();
    assert_eq!(vectors["protocol"], PROTOCOL);
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &Request::Stats(None)).unwrap();
    assert_eq!(vectors["empty_stats_request"], serde_json::json!(bytes));
    bytes.clear();
    write_reply(&mut bytes, &Reply::Stats(UncommittedLineStats::default())).unwrap();
    assert_eq!(vectors["empty_stats_reply"], serde_json::json!(bytes));
}

#[test]
fn binary_requests_preserve_paths_options_and_variants() {
    let mut buf = vec![];
    let requests = [
        Request::Stats(None),
        Request::Stats(Some(vec![])),
        Request::Stats(Some(vec![FileStatus {
            path: "a:b.λ".into(),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: Some(SubmoduleChanges {
                commit_changed: true,
                tracked_changes: false,
                untracked: true,
            }),
        }])),
        Request::Blame(
            "src/λ\nfile".into(),
            BlameSource::Revision(Some("HEAD~1".into())),
        ),
        Request::Blame(
            "sample".into(),
            BlameSource::WorkingTree(DiffArea::Unstaged),
        ),
    ];
    for request in &requests {
        write_frame(&mut buf, request).unwrap()
    }
    let mut stream = buf.as_slice();
    for request in requests {
        assert_eq!(read_frame::<Request>(&mut stream).unwrap(), request)
    }
    assert!(stream.is_empty());
}

fn line() -> BlameLine {
    BlameLine {
        commit_id: "abc".into(),
        author: "Zoë".into(),
        author_time_unix: Some(-1),
        summary: "fix".into(),
        body: Some("message\nλ".into()),
        line: "sample".into(),
        prior_exists: true,
        source_path: Some("src/old".into()),
        prior_commit: Some("def".into()),
    }
}

#[test]
fn metadata_is_shared_only_when_all_fields_match() {
    let mut lines = vec![line(); 10];
    lines[1].commit_id = "other".into();
    lines[2].author = "other".into();
    lines[3].author_time_unix = None;
    lines[4].summary = "".into();
    lines[5].body = None;
    lines[6].prior_exists = false;
    lines[7].source_path = None;
    lines[8].prior_commit = None;
    lines[9].line = "\0👋".into();
    let mut stream = vec![];
    for rows in [vec![], lines.clone(), vec![line(); 2048]] {
        write_reply(&mut stream, &Reply::Blame(rows)).unwrap();
    }
    assert!(
        stream.len() < 32 * 1024,
        "repeated metadata must stay compact"
    );
    let mut stream = stream.as_slice();
    assert!(matches!(read_reply(&mut stream).unwrap(),Reply::Blame(v) if v.is_empty()));
    let Reply::Blame(decoded) = read_reply(&mut stream).unwrap() else {
        panic!()
    };
    assert_eq!(decoded, lines);
    assert!(Arc::ptr_eq(&decoded[0].commit_id, &decoded[9].commit_id));
    assert!(matches!(read_reply(&mut stream).unwrap(),Reply::Blame(v) if v==vec![line();2048]));
    assert!(stream.is_empty());
}

#[test]
fn unsupported_and_stats_are_distinct_from_annotation_tables() {
    let mut stats = UncommittedLineStats::default();
    stats.staged.insert("λ".into(), LineStats::UNKNOWN);
    stats.unstaged.insert(
        "new".into(),
        LineStats {
            additions: Some(12),
            deletions: Some(0),
            edit: None,
        },
    );
    let mut bytes = vec![];
    write_reply(&mut bytes, &Reply::Unavailable).unwrap();
    write_reply(&mut bytes, &Reply::Stats(stats.clone())).unwrap();
    let mut input = bytes.as_slice();
    assert!(matches!(
        read_reply(&mut input).unwrap(),
        Reply::Unavailable
    ));
    assert!(matches!(read_reply(&mut input).unwrap(),Reply::Stats(v) if v==stats));
    assert!(input.is_empty());
}

#[test]
fn oversized_blame_falls_back_and_corrupt_replies_fail() {
    let bytes = codec::encode_reply(&Reply::Blame(vec![line()]), 8).unwrap();
    assert!(matches!(
        codec::decode_reply(&bytes, 8).unwrap(),
        Reply::Unavailable
    ));
    let mut bytes = codec::encode_reply(&Reply::Blame(vec![line()]), 4096).unwrap();
    assert!(codec::decode_reply(&[], 4096).is_err());
    bytes.remove(0);
    *bytes.last_mut().unwrap() = 255;
    assert!(codec::decode_reply(&bytes, 4096).is_err());
    let mut bytes = codec::encode_reply(&Reply::Blame(vec![line()]), 4096).unwrap();
    bytes.remove(bytes.len() - 2);
    assert!(codec::decode_reply(&bytes, 4096).is_err());
}
