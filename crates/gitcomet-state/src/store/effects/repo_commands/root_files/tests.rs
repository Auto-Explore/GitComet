use super::*;

fn template(file: TemplateFile, name: &str, contents: &str) -> Arc<Template> {
    Arc::new(Template::new(file, name.to_owned(), contents.as_bytes().to_vec()).unwrap())
}

fn rust() -> Arc<Template> {
    template(TemplateFile::Gitignore, "Rust", "target/\n")
}

fn unity() -> Arc<Template> {
    template(TemplateFile::Gitattributes, "Unity", "* text=auto\n")
}

#[track_caller]
fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

fn add(dir: &Path, templates: &[Arc<Template>]) -> Result<String, Error> {
    add_templates_in_workdir(&Mutex::default(), dir, templates).map(|output| output.stdout)
}

#[test]
fn templates_go_into_their_files_and_the_message_says_what_was_there() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let node = template(TemplateFile::Gitignore, "Node", "node_modules/\n");
    assert_eq!(add(dir, &[rust()]).unwrap(), "Added Rust to .gitignore");
    assert!(!dir.join(".gitattributes").exists());
    assert_eq!(
        add(dir, &[unity(), node.clone(), rust()]).unwrap(),
        "Added Node to .gitignore. Rust was already in .gitignore. Added Unity to .gitattributes."
    );
    assert_eq!(
        read(dir, ".gitignore"),
        "# Rust\ntarget/\n\n# Node\nnode_modules/\n"
    );
    assert_eq!(read(dir, ".gitattributes"), "# Unity\n* text=auto\n");
    let written = std::fs::metadata(dir.join(".gitignore"))
        .unwrap()
        .modified();
    assert_eq!(
        add(dir, &[rust(), node]).unwrap(),
        "Rust, Node were already in .gitignore"
    );
    let now = std::fs::metadata(dir.join(".gitignore"))
        .unwrap()
        .modified();
    assert_eq!(now.unwrap(), written.unwrap(), "nothing to write");
}

#[test]
fn a_file_that_must_be_refused_leaves_the_other_alone() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(dir.join(".gitattributes"), b"\xff\xfe*\0\n\0").unwrap();
    let error = add(dir, &[rust(), unity()]).unwrap_err().to_string();
    assert!(
        error.contains(".gitattributes is in an encoding Git cannot read"),
        "{error}"
    );
    assert_eq!(read(dir, ".gitignore"), "*.log\n");
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_repository_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim");
    std::fs::write(&victim, "original\n").unwrap();
    std::os::unix::fs::symlink(&victim, dir.join(".gitattributes")).unwrap();
    assert!(add(dir, &[rust(), unity()]).is_err());
    assert!(append_gitattributes_rule_in_workdir(&Mutex::default(), dir, "* -text").is_err());
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original\n");
    assert!(!dir.join(".gitignore").exists());
}

#[test]
fn an_edit_between_reading_and_saving_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for name in [".gitignore", ".gitattributes"] {
        for before in [None, Some("old\n")] {
            let path = dir.join(name);
            let _ = std::fs::remove_file(&path);
            if let Some(before) = before {
                std::fs::write(&path, before).unwrap();
            }
            let file = RootFile::read(dir, name).unwrap();
            std::fs::write(&path, "from another editor\n").unwrap();
            assert!(file.save(&mut Filesystem::default(), b"ours\n").is_err());
            assert_eq!(
                read(dir, name),
                "from another editor\n",
                "{name} {before:?}"
            );
        }
    }
}

#[test]
fn a_failure_after_the_first_file_says_what_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::write(dir.join(".gitattributes"), "* -text\n").unwrap();
    let prepared = prepare_templates(dir, &[rust(), unity()]).unwrap();
    std::fs::write(dir.join(".gitattributes"), "*.sh eol=lf\n").unwrap();
    let error = save_templates(&mut Filesystem::default(), &prepared)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Added Rust to .gitignore. .gitattributes was not changed: "),
        "{error}"
    );
    assert_eq!(read(dir, ".gitignore"), "# Rust\ntarget/\n");
    assert_eq!(read(dir, ".gitattributes"), "*.sh eol=lf\n");
}

#[test]
fn rules_are_added_without_changing_the_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let engine = Mutex::default();
    let rule = "/a.txt encoding=koi8-r";
    std::fs::write(dir.join(".gitattributes"), b"# caf\xe9\r\n").unwrap();
    let first = append_gitattributes_rule_in_workdir(&engine, dir, rule).unwrap();
    assert_eq!(first.stdout, "");
    let again = append_gitattributes_rule_in_workdir(&engine, dir, rule).unwrap();
    assert_eq!(again.stdout, gitattributes::NOTHING_TO_ADD);
    assert_eq!(
        std::fs::read(dir.join(".gitattributes")).unwrap(),
        b"# caf\xe9\r\n/a.txt encoding=koi8-r\r\n"
    );
    std::fs::write(dir.join(".gitignore"), b"caf\xe9\n").unwrap();
    let error = append_gitignore_patterns_in_workdir(&engine, dir, &["x".to_owned()]);
    let error = error.unwrap_err().to_string();
    assert!(error.contains(".gitignore is not valid UTF-8"), "{error}");
}
