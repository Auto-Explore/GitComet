use super::*;

fn entry() -> ShelfEntry {
    ShelfEntry {
        id: ShelfId::parse("shelf-1700000000-000000042").unwrap(),
        time: 1_700_000_000,
        branch: Some("feature/login".into()),
        base: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
        name: "Half-done login form".into(),
        files: vec![
            ShelfFile {
                status: ShelfFileStatus::Modified,
                patch: PatchName::numbered(0),
                path: PathBuf::from("src/a b.rs"),
                old_path: None,
            },
            ShelfFile {
                status: ShelfFileStatus::Renamed,
                patch: PatchName::numbered(1),
                path: PathBuf::from("docs/new.md"),
                old_path: Some(PathBuf::from("docs/old.md")),
            },
            ShelfFile {
                status: ShelfFileStatus::Untracked,
                patch: PatchName::numbered(2),
                path: PathBuf::from("notes.txt"),
                old_path: None,
            },
        ],
    }
}

#[test]
fn entries_round_trip_through_their_index_files() {
    let entry = entry();
    let parsed = ShelfEntry::parse(entry.id.as_str(), &entry.meta_text(), &entry.files_text());
    assert_eq!(parsed, Some(entry));
}

#[test]
fn detached_entries_have_no_branch() {
    let mut entry = entry();
    entry.branch = None;
    let parsed =
        ShelfEntry::parse(entry.id.as_str(), &entry.meta_text(), &entry.files_text()).unwrap();
    assert_eq!(parsed.branch, None);
}

#[test]
fn ids_and_patch_names_cannot_name_other_paths() {
    for id in [
        "../x",
        "shelf-",
        "shelf-1/2",
        "shelf-..",
        "x-1",
        "shelf-1\\2",
        "shelf-a",
    ] {
        assert_eq!(ShelfId::parse(id), None, "{id}");
    }
    assert!(ShelfId::parse("shelf-1-2").is_some());
    for name in [
        "../file-1.patch",
        "file-.patch",
        "file-1.patch/x",
        "file-x.patch",
    ] {
        assert_eq!(PatchName::parse(name), None, "{name}");
    }
    assert!(PatchName::parse("file-12.patch").is_some());
}

#[test]
fn hostile_index_files_are_rejected() {
    let entry = entry();
    let meta = entry.meta_text();
    let id = entry.id.as_str();
    for files in [
        "M\0../x.patch\0a\0\0",
        "M\0file-0.patch\0../a\0\0",
        "M\0file-0.patch\0/etc/passwd\0\0",
        "M\0file-0.patch\0C:/x\0\0",
        "M\0file-0.patch\0a\\b\0\0",
        "R\0file-0.patch\0a\0\0",
        "M\0file-0.patch\0a\0b\0",
        "Z\0file-0.patch\0a\0\0",
        "M\0file-0.patch\0a",
        "",
    ] {
        assert_eq!(ShelfEntry::parse(id, &meta, files), None, "{files:?}");
    }
    // The folder must match the id written inside it.
    assert_eq!(
        ShelfEntry::parse("shelf-1-1", &meta, &entry.files_text()),
        None
    );
    assert_eq!(
        ShelfEntry::parse(
            id,
            "shelf-1700000000-000000042\nnot a time\n\nabc\nx\n",
            &entry.files_text()
        ),
        None
    );
}

#[test]
fn new_ids_sort_by_time() {
    let early = ShelfId::for_time(UNIX_EPOCH + Duration::new(1_700_000_000, 500));
    let late = ShelfId::for_time(UNIX_EPOCH + Duration::new(1_700_000_000, 5_000));
    assert_eq!(early.as_str(), "shelf-1700000000-000000500");
    assert!(early < late);
    assert!(ShelfId::parse(early.as_str()).is_some());
}

#[test]
fn requests_need_a_one_line_name_and_files() {
    let request = |name: &str, paths: &[&str]| ShelfRequest {
        name: name.into(),
        paths: paths.iter().map(PathBuf::from).collect(),
        keep_local: false,
        expected_head: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
    };
    assert_eq!(
        request(" ", &["a"]).validate(),
        Err(ShelfRequestError::EmptyName)
    );
    assert_eq!(
        request("a\nb", &["a"]).validate(),
        Err(ShelfRequestError::BadName)
    );
    assert_eq!(
        request(&"x".repeat(201), &["a"]).validate(),
        Err(ShelfRequestError::BadName)
    );
    assert_eq!(
        request("wip", &[]).validate(),
        Err(ShelfRequestError::NoFiles)
    );
    assert_eq!(request("wip", &["a"]).validate(), Ok(()));
}
