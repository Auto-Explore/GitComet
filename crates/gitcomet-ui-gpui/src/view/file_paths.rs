use gitcomet_core::domain::DiffTarget;
use std::path::{Path, PathBuf};

pub(super) fn resolve_checkout_file_path(workdir: &Path, path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::Prefix(_)
                    | std::path::Component::RootDir
            )
        })
    {
        return Err("Refusing to open path outside repository".to_string());
    }
    Ok(normalize_platform_path(workdir.join(path)))
}

fn normalize_platform_path(path: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let mut normalized = PathBuf::new();
        for component in path.components() {
            normalized.push(component.as_os_str());
        }
        normalized
    }

    #[cfg(not(target_os = "windows"))]
    {
        path
    }
}

pub(super) fn path_text_for_copy(path: &Path) -> String {
    normalize_platform_path(path.to_path_buf())
        .display()
        .to_string()
}

pub(super) fn absolute_diff_path(workdir: &Path, target: &DiffTarget) -> Option<PathBuf> {
    let root = target.worktree().unwrap_or(workdir);
    let path = target.file_path()?;
    if !root.is_absolute() || path.as_os_str().is_empty() {
        return None;
    }
    resolve_checkout_file_path(root, path).ok()
}

pub(super) fn copy_absolute_path(path: &Path, window: &gpui::Window, cx: &mut gpui::App) {
    crate::clipboard::copy_text(
        window.window_handle().window_id(),
        path_text_for_copy(path),
        crate::clipboard::CopySource::FilePathShortcut,
        "Absolute path",
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::absolute_diff_path;
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    use std::path::Path;

    #[test]
    fn copy_uses_the_rendered_checkout_without_requiring_the_file_to_exist() {
        let root = std::env::temp_dir();
        let target = |path: &str| DiffTarget::working_tree(path.into(), DiffArea::Unstaged);
        let file = target("src/new file.rs");
        let submodule = root.join("modules/dep");
        assert_eq!(
            absolute_diff_path(&submodule, &file),
            Some(submodule.join("src/new file.rs"))
        );
        let linked = root.join("linked");
        assert_eq!(
            absolute_diff_path(&root, &file.in_worktree(linked.clone())),
            Some(linked.join("src/new file.rs"))
        );
        assert!(absolute_diff_path(&root, &target("../other")).is_none());
        assert!(absolute_diff_path(Path::new(""), &target("snapshot")).is_none());
        assert!(absolute_diff_path(&root, &target("")).is_none());
    }
}
