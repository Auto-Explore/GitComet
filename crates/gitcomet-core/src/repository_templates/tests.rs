use super::*;

fn template(name: &str, contents: &[u8]) -> Template {
    Template::new(TemplateFile::Gitignore, name.to_owned(), contents.to_vec()).unwrap()
}

#[track_caller]
fn added(existing: &[u8], template: &Template) -> Vec<u8> {
    let updated = append(existing, template)
        .unwrap()
        .expect("something to add");
    assert_eq!(
        append(&updated, template),
        Ok(None),
        "a second time adds nothing"
    );
    updated
}

#[test]
fn a_template_goes_whole_under_its_name_at_the_end() {
    let rust = template("Rust", b"target/\n\n*.log\n");
    assert_eq!(added(b"", &rust), b"# Rust\ntarget/\n\n*.log\n");
    assert_eq!(
        added(b"*.log\n!keep.log", &rust),
        b"*.log\n!keep.log\n\n# Rust\ntarget/\n\n*.log\n",
        "a line that is there already is added again, since the last one wins"
    );
    assert_eq!(added(b"a\n\n", &rust), b"a\n\n# Rust\ntarget/\n\n*.log\n");
    assert_eq!(
        added(b"target/\n\n*.log\n", &rust),
        b"target/\n\n*.log\n\n# Rust\ntarget/\n\n*.log\n",
        "the same lines without the name may have been overridden since"
    );
    assert_eq!(
        append(b"# Rust\ntarget/\n\n*.log\n!keep.log\n", &rust),
        Ok(None)
    );
}

#[test]
fn two_templates_with_the_same_lines_are_both_added() {
    let first = added(b"", &template("One", b"*.log\n"));
    assert_eq!(
        added(&first, &template("Two", b"*.log\n")),
        b"# One\n*.log\n\n# Two\n*.log\n"
    );
}

#[test]
fn line_endings_follow_the_file_and_do_not_hide_a_template() {
    let unix = template("Rust", b"a\nb");
    let windows = template("Rust", b"a\r\nb\r\n");
    assert_eq!(added(b"x\r\n", &unix), b"x\r\n\r\n# Rust\r\na\r\nb\r\n");
    assert_eq!(added(b"x\n", &windows), b"x\n\n# Rust\na\nb\n");
    assert_eq!(added(b"", &windows), b"# Rust\r\na\r\nb\r\n");
    assert_eq!(added(b"x", &windows), b"x\r\n\r\n# Rust\r\na\r\nb\r\n");
    assert_eq!(append(b"# Rust\r\na\r\nb\r\n", &unix), Ok(None));
    assert_eq!(append(b"\xef\xbb\xbf# Rust\na\nb", &windows), Ok(None));
}

#[test]
fn bytes_that_are_not_utf8_pass_through() {
    let latin = template("Caf\u{e9}", b"caf\xe9/\n");
    assert_eq!(
        added(b"\xe4\n", &latin),
        b"\xe4\n\n# Caf\xc3\xa9\ncaf\xe9/\n"
    );
    assert_eq!(
        template("Rust", b"\xef\xbb\xbfa\n"),
        template("Rust", b"a\n")
    );
}

#[test]
fn utf16_is_refused_on_either_side() {
    let rust = template("Rust", b"a\n");
    for wide in [&b"\xff\xfea\0\n\0"[..], b"\xfe\xff\0a", b"a\0"] {
        assert_eq!(append(wide, &rust), Err(NotText));
        let refused = Template::new(TemplateFile::Gitignore, "Rust".into(), wide.to_vec());
        assert_eq!(refused, Err(TemplateRefusal::NotText));
    }
}

#[test]
fn a_template_that_cannot_be_used_says_why() {
    let new = |name: &str, contents: Vec<u8>| {
        Template::new(TemplateFile::Gitignore, name.to_owned(), contents).err()
    };
    let limit = MAX_TEMPLATE_BYTES as usize;
    assert_eq!(new("Rust", vec![b'a'; limit]), None);
    assert_eq!(
        new("Rust", vec![b'a'; limit + 1]),
        Some(TemplateRefusal::TooLarge)
    );
    assert_eq!(new("a\n*", b"a".to_vec()), Some(TemplateRefusal::Name));
    for empty in [&b""[..], b" \r\n\n", UTF8_BOM] {
        assert_eq!(new("Rust", empty.to_vec()), Some(TemplateRefusal::Empty));
    }
}

fn listed(folder: &Path) -> Vec<(TemplateFile, String, Option<TemplateRefusal>)> {
    list(folder)
        .unwrap()
        .into_iter()
        .map(|listed| (listed.file, listed.name, listed.template.err()))
        .collect()
}

#[test]
fn the_folder_lists_what_ends_in_either_name() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(listed(&folder.path().join("none")), []);
    for (name, contents) in [
        ("rust.gitignore", &b"target/\n"[..]),
        ("C++.GitIgnore", b"*.o\n"),
        (".gitignore", b"*.log\n"),
        ("Unity.gitattributes", b"* text=auto\n"),
        ("Empty.gitattributes", b""),
        ("Rust.gitignore.bak", b"x\n"),
        ("gitignore", b"x\n"),
        ("notes.txt", b"x\n"),
    ] {
        std::fs::write(folder.path().join(name), contents).unwrap();
    }
    std::fs::create_dir(folder.path().join("Folder.gitignore")).unwrap();
    use TemplateFile::{Gitattributes, Gitignore};
    assert_eq!(
        listed(folder.path()),
        [
            (Gitignore, ".gitignore".to_owned(), None),
            (Gitignore, "C++".to_owned(), None),
            (Gitignore, "rust".to_owned(), None),
            (
                Gitattributes,
                "Empty".to_owned(),
                Some(TemplateRefusal::Empty)
            ),
            (Gitattributes, "Unity".to_owned(), None),
        ]
    );
}

#[cfg(unix)]
#[test]
fn links_are_followed_and_a_broken_one_is_listed_as_unreadable() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("mine"), b"target/\n").unwrap();
    let link = |target: &str, name: &str| {
        std::os::unix::fs::symlink(elsewhere.path().join(target), folder.path().join(name)).unwrap()
    };
    link("mine", "Mine.gitignore");
    link("gone", "Gone.gitignore");
    assert_eq!(
        listed(folder.path()),
        [
            (
                TemplateFile::Gitignore,
                "Gone".to_owned(),
                Some(TemplateRefusal::Unreadable)
            ),
            (TemplateFile::Gitignore, "Mine".to_owned(), None),
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf8_is_listed_but_off() {
    use std::os::unix::ffi::OsStrExt as _;
    let folder = tempfile::tempdir().unwrap();
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.gitignore");
    std::fs::write(folder.path().join(name), b"x\n").unwrap();
    assert_eq!(
        listed(folder.path()),
        [(
            TemplateFile::Gitignore,
            "caf\u{fffd}".to_owned(),
            Some(TemplateRefusal::Name)
        )]
    );
}
