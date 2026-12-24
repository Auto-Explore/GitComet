use super::*;
use crate::domain::{DiffArea, FileStatusKind, LineStats, SubmoduleChanges};
use std::sync::Arc;

#[test]
fn mismatched_reply_kinds_invalidate_the_pipe_but_declines_do_not() {
    let stats = Request::Stats(None);
    let blame = Request::Blame("file".into(), BlameSource::Revision(None));
    let counts = Reply::Stats(UncommittedLineStats::default());
    let annotations = Reply::Blame(vec![]);
    assert!(stats.accepts(&counts) && !stats.accepts(&annotations));
    assert!(blame.accepts(&annotations) && !blame.accepts(&counts));
    assert!(stats.accepts(&Reply::Unavailable) && blame.accepts(&Reply::Unavailable));
}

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

#[test]
fn restored_blame_charges_text_shared_metadata_and_each_historical_path() {
    let rows = vec![line(), line()];
    let bytes = codec::encode_reply(&Reply::Blame(rows.clone()), 1024).unwrap();
    let row = &rows[0];
    let metadata = row.commit_id.len()
        + row.author.len()
        + row.summary.len()
        + row.body.as_ref().unwrap().len()
        + row.prior_commit.as_ref().unwrap().len();
    let budget = metadata + rows.len() * (row.line.len() + "src/old".len());
    assert!(matches!(codec::decode_reply(&bytes, budget).unwrap(), Reply::Blame(v) if v == rows));
    assert!(codec::decode_reply(&bytes, budget - 1).is_err());
}

#[test]
fn linux_stats_keys_are_never_silently_merged_by_the_host() {
    use std::collections::BTreeMap;
    // Generate the same v4 Serde payload that Linux emits, even on a host
    // where PathBuf equality would already have lost the second key.
    #[derive(Serialize)]
    struct LinuxStats {
        staged: BTreeMap<&'static str, LineStats>,
        unstaged: BTreeMap<&'static str, LineStats>,
    }
    let counts = LineStats::UNKNOWN;
    for same_area in [true, false] {
        let mut stats = LinuxStats {
            staged: BTreeMap::from([("a/b", counts)]),
            unstaged: BTreeMap::new(),
        };
        let other = if same_area {
            &mut stats.staged
        } else {
            &mut stats.unstaged
        };
        other.insert(r"a\b", (Some(7), Some(1)).into());
        let mut bytes = codec::encode(&stats).unwrap();
        bytes.push(0); // v4 stats tag
        let mut stream = Vec::new();
        framing::send(&mut stream, &bytes, REPLY_LIMIT).unwrap();
        write_reply(&mut stream, &Reply::Blame(vec![line()])).unwrap();
        let input = &mut stream.as_slice();
        let reply = read_reply(input).unwrap();
        if cfg!(windows) {
            assert!(matches!(reply, Reply::Unavailable));
        } else {
            assert!(matches!(reply, Reply::Stats(v) if v.staged.len()+v.unstaged.len() == 2));
        }
        assert!(matches!(read_reply(input).unwrap(),Reply::Blame(v) if v == vec![line()]));
        assert!(input.is_empty());
    }
}

#[test]
fn short_pipe_reads_keep_mixed_stats_and_annotations_in_sync() {
    struct Split<'a>(&'a [u8]);
    impl Read for Split<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(3);
            self.0.read(&mut buf[..n])
        }
    }
    let mut stats = UncommittedLineStats::default();
    let mut edit = crate::edit_signature::EditSignatureBuilder::default();
    edit.added(b"new");
    edit.removed(b"previous");
    let edited = LineStats {
        additions: Some(u32::MAX),
        deletions: None,
        edit: edit.finish(),
    };
    for i in 0..257 {
        let path = PathBuf::from(format!("src/{i}\tλ\nfile"));
        stats.staged.insert(
            path.clone(),
            if i % 2 == 0 {
                edited
            } else {
                LineStats::UNKNOWN
            },
        );
        stats.unstaged.insert(path, (Some(0), Some(i)).into());
    }
    let mut rows = vec![line(); 4];
    rows[1].body = Some("".into());
    rows[1].author_time_unix = Some(i64::MIN);
    rows[2].line = "🦀\0\n".repeat(1024);
    let mut bytes = Vec::new();
    write_reply(&mut bytes, &Reply::Stats(stats.clone())).unwrap();
    write_reply(&mut bytes, &Reply::Blame(rows.clone())).unwrap();
    let mut input = Split(&bytes);
    assert!(matches!(read_reply(&mut input).unwrap(), Reply::Stats(v) if v == stats));
    assert!(matches!(read_reply(&mut input).unwrap(), Reply::Blame(v) if v == rows));
    assert!(input.0.is_empty());
}

#[test]
#[ignore = "allocates two large maps and a multi-frame reply"]
fn large_stats_preserve_both_maps_across_the_real_frame_boundary() {
    let mut counts = UncommittedLineStats::default();
    let dir = "x".repeat(155);
    for i in 0..100_000u32 {
        let path = PathBuf::from(format!(
            "src/{dir}/{dir}/{i:06}-path-λ-\t-name-\n-explicitly-long.txt"
        ));
        counts
            .unstaged
            .insert(path.clone(), (Some(i), Some(u32::MAX - i)).into());
        if i % 20 == 0 {
            counts.staged.insert(path, (Some(0), Some(i)).into());
        }
    }
    let reply = Reply::Stats(counts);
    let mut bytes = Vec::new();
    write_reply(&mut bytes, &reply).unwrap();
    let second_header = size_of::<u32>() + LIMIT;
    assert!(bytes.len() > second_header + size_of::<u32>());
    assert!(read_reply(&mut &bytes[..second_header + 3]).is_err());
    write_reply(&mut bytes, &Reply::Unavailable).unwrap();

    let mut input = bytes.as_slice();
    let Reply::Stats(expected) = reply else {
        unreachable!()
    };
    assert!(matches!(read_reply(&mut input).unwrap(), Reply::Stats(v) if v == expected));
    assert!(matches!(
        read_reply(&mut input).unwrap(),
        Reply::Unavailable
    ));
    assert!(input.is_empty());
}
