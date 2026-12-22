use super::super::*;

fn change(path: &str) -> CommitFileChange {
    CommitFileChange::new(path.into(), FileStatusKind::Modified)
}

#[test]
fn a_change_is_inside_the_folder_it_touches() {
    let folder = Path::new("src/app");
    for (change, inside) in [
        (change("src/app/a.rs"), true),
        (change("src/app/deep/a.rs"), true),
        (change("src/application.rs"), false),
        (change("src/other/app/a.rs"), false),
        (change("src/app"), false),
        (change("src/app").with_submodule(true), true),
        (
            change("a.rs").with_old_path(Some("src/app/a.rs".into())),
            true,
        ),
        (
            change("src/app/a.rs").with_old_path(Some("a.rs".into())),
            true,
        ),
        (change("a.rs").with_old_path(Some("src/app".into())), false),
        (change("a.rs").with_old_path(Some("b.rs".into())), false),
    ] {
        assert_eq!(change.is_inside(folder), inside, "{change:?}");
    }
}
