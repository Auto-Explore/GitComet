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

fn canonical(dir: &Path) -> PathBuf {
    gitcomet_core::path_utils::canonicalize_or_original(dir.to_path_buf())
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
    let path = canonical(dir).join(".gitattributes");
    assert_eq!(
        error,
        format!(
            ".gitattributes is in an encoding Git cannot read; edit it manually\n{}",
            path.display()
        )
    );
    assert_eq!(read(dir, ".gitignore"), "*.log\n");
}

#[test]
fn a_file_that_cannot_be_read_is_named_before_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::create_dir(dir.join(".gitignore")).unwrap();
    let error = add(dir, &[rust()]).unwrap_err().to_string();
    let path = canonical(dir).join(".gitignore");
    assert!(
        error.starts_with(".gitignore could not be read: ")
            && error.ends_with(&format!("\n{}", path.display())),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_new_file_gets_the_mode_any_new_file_gets() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    add(dir, &[rust(), unity()]).unwrap();
    std::fs::write(dir.join("sibling"), "").unwrap();
    let mode = |name| std::fs::metadata(dir.join(name)).unwrap().permissions();
    assert_eq!(mode(".gitignore"), mode("sibling"));
    assert_eq!(mode(".gitattributes"), mode("sibling"));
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
        error.starts_with(
            "Added Rust to .gitignore. .gitattributes could not be saved: The original changed"
        ),
        "{error}"
    );
    let path = canonical(dir).join(".gitattributes").display().to_string();
    assert_eq!(error.matches(&path).count(), 1, "{error}");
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
