use super::git_fixture::git_command;

/// The filter `git lfs install` configures.
pub const LFS_FILTER: [(&str, &str); 4] = [
    ("filter.lfs.process", "git-lfs filter-process"),
    ("filter.lfs.clean", "git-lfs clean -- %f"),
    ("filter.lfs.smudge", "git-lfs smudge -- %f"),
    ("filter.lfs.required", "true"),
];

/// Whether git-lfs is installed. A run that sets `GITCOMET_REQUIRE_GIT_LFS=1`
/// fails without it instead of skipping the test.
pub fn git_lfs_available() -> bool {
    let available = git_command()
        .args(["lfs", "version"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !available {
        assert!(
            std::env::var("GITCOMET_REQUIRE_GIT_LFS").as_deref() != Ok("1"),
            "git-lfs is required for this test run",
        );
        eprintln!("skipping: git-lfs is not installed");
    }
    available
}
