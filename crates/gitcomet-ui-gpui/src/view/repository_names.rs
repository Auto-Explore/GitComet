use super::*;
use std::path::Path;

pub(super) fn custom_name(repo: &RepoState) -> Option<&str> {
    repo.shared_preferences
        .as_ref()?
        .preferences
        .custom_name
        .as_deref()
}

pub(super) fn tab_parts(repo: &RepoState) -> (SharedString, Option<SharedString>) {
    let path = &repo.spec.workdir;
    match custom_name(repo) {
        Some(name) => (
            name.to_owned().into(),
            repo.is_linked_worktree
                .then(|| path_display::repo_path_name(path)),
        ),
        None => (path_display::repo_path_name(path), None),
    }
}

pub(super) fn display_name(repo: &RepoState) -> SharedString {
    label(
        &repo.spec.workdir,
        custom_name(repo),
        repo.is_linked_worktree,
    )
}

pub(crate) fn label(path: &Path, name: Option<&str>, linked: bool) -> SharedString {
    match name {
        Some(name) if linked => format!("{name} · {}", path_display::repo_path_name(path)).into(),
        Some(name) => name.to_owned().into(),
        None => path_display::repo_path_name(path),
    }
}
