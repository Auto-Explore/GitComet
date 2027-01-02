#[cfg(target_os = "linux")]
pub(crate) mod pictures;

pub(crate) use gitcomet_ui_kit::test_support::{painted_control_quads, refresh_and_draw};

/// Match the paths used by repository opens and native transfers even when
/// the system temp directory uses a symlink or a Windows short name.
pub(crate) fn canonical_tempdir() -> tempfile::TempDir {
    use gitcomet_core::path_utils::strip_windows_verbatim_prefix;

    let root = std::env::temp_dir().canonicalize().unwrap();
    tempfile::tempdir_in(strip_windows_verbatim_prefix(root)).unwrap()
}

/// Runs `git -C dir args…`, asserting it succeeds; returns its stdout.
pub(crate) fn git(dir: &std::path::Path, args: &[&str]) -> Vec<u8> {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .args(["-c", "commit.gpgsign=false"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
