#[cfg(test)]
use std::fs;
#[cfg(test)]
use std::process::Output;
#[cfg(all(test, unix))]
use std::{fs::Permissions, os::unix::fs::PermissionsExt as _};

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub(crate) mod coordination;

#[derive(Clone, Debug, Eq, PartialEq)]
struct TestGitCommandEnvironment {
    global_config: PathBuf,
    home_dir: PathBuf,
    xdg_config_home: PathBuf,
    gnupg_home: PathBuf,
}

static TEST_GIT_COMMAND_ENVIRONMENT: OnceLock<TestGitCommandEnvironment> = OnceLock::new();

pub fn install_test_git_command_environment(
    global_config: PathBuf,
    home_dir: PathBuf,
    xdg_config_home: PathBuf,
    gnupg_home: PathBuf,
) {
    let env = TestGitCommandEnvironment {
        global_config,
        home_dir,
        xdg_config_home,
        gnupg_home,
    };
    if let Some(existing) = TEST_GIT_COMMAND_ENVIRONMENT.get() {
        assert_eq!(
            existing, &env,
            "test git command environment already initialized"
        );
        return;
    }
    let _ = TEST_GIT_COMMAND_ENVIRONMENT.set(env);
}

pub(crate) fn apply_git_command_environment(cmd: &mut Command) {
    let Some(env) = TEST_GIT_COMMAND_ENVIRONMENT.get() else {
        return;
    };

    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_CONFIG_GLOBAL", &env.global_config);
    cmd.env("HOME", &env.home_dir);
    cmd.env("XDG_CONFIG_HOME", &env.xdg_config_home);
    cmd.env("GNUPGHOME", &env.gnupg_home);
    cmd.arg("-c").arg("protocol.file.allow=always");
}

pub fn allow_test_repo_local_mergetool_command(repo: &Path, tool_name: &str) {
    crate::repo::allow_test_repo_local_mergetool_command(repo, tool_name);
}

pub fn open_test_repo_with_trusted_config(
    workdir: &Path,
    config: &[&str],
) -> std::sync::Arc<dyn gitcomet_core::services::GitRepository> {
    let options = gix::open::Options::isolated().config_overrides(config.iter().copied());
    let repo = crate::open::open_worktree_repo_with_options(workdir, options).unwrap();
    std::sync::Arc::new(crate::repo::GixRepo::new(workdir.to_owned(), repo.into_sync()).unwrap())
}

#[cfg(test)]
struct TestGitEnv {
    _root: tempfile::TempDir,
    global_config: PathBuf,
    home_dir: PathBuf,
    xdg_config_home: PathBuf,
    gnupg_home: PathBuf,
}

#[cfg(test)]
fn ensure_isolated_git_test_env() -> &'static TestGitEnv {
    static ENV: OnceLock<TestGitEnv> = OnceLock::new();
    ENV.get_or_init(|| {
        let root = tempfile::tempdir().expect("test git env tempdir");
        let home_dir = root.path().join("home");
        let xdg_config_home = root.path().join("xdg");
        let gnupg_home = root.path().join("gnupg");
        let global_config = root.path().join("gitconfig");

        fs::create_dir_all(&home_dir).expect("test git home");
        fs::create_dir_all(&xdg_config_home).expect("test git xdg config home");
        fs::create_dir_all(&gnupg_home).expect("test gnupg home");
        fs::write(&global_config, "").expect("test global git config");

        #[cfg(unix)]
        fs::set_permissions(&gnupg_home, Permissions::from_mode(0o700))
            .expect("test gnupg home permissions");

        crate::install_test_git_command_environment(
            global_config.clone(),
            home_dir.clone(),
            xdg_config_home.clone(),
            gnupg_home.clone(),
        );

        TestGitEnv {
            _root: root,
            global_config,
            home_dir,
            xdg_config_home,
            gnupg_home,
        }
    })
}

#[cfg(test)]
pub(crate) fn git_command() -> Command {
    let env = ensure_isolated_git_test_env();
    let mut cmd = gitcomet_core::test_support::git_fixture::git_command();
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_CONFIG_GLOBAL", &env.global_config);
    cmd.env("HOME", &env.home_dir);
    cmd.env("XDG_CONFIG_HOME", &env.xdg_config_home);
    cmd.env("GNUPGHOME", &env.gnupg_home);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GCM_INTERACTIVE", "Never");
    cmd.env("GIT_ALLOW_PROTOCOL", "file");
    cmd
}

#[cfg(test)]
pub(crate) fn git_output(workdir: &Path, args: &[&str]) -> Output {
    git_command()
        .arg("-C")
        .arg(workdir)
        .args(args)
        .output()
        .expect("spawn git")
}

#[cfg(test)]
pub(crate) fn git_success(workdir: &Path, args: &[&str]) {
    let output = git_output(workdir, args);
    assert!(
        output.status.success(),
        "git {:?} failed\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Trimmed stdout of a git command that must succeed.
#[cfg(test)]
pub(crate) fn git_stdout(workdir: &Path, args: &[&str]) -> String {
    let output = git_output(workdir, args);
    assert!(
        output.status.success(),
        "git {:?} failed\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf8 stdout")
        .trim()
        .to_string()
}

#[cfg(test)]
pub(crate) fn git_expect_failure(workdir: &Path, args: &[&str]) -> Output {
    let output = git_output(workdir, args);
    assert!(
        !output.status.success(),
        "expected git {:?} to fail\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[cfg(test)]
pub(crate) fn init_test_repo(workdir: &Path) {
    git_success(workdir, &["init"]);
    configure_test_repo(workdir);
}

#[cfg(test)]
pub(crate) fn init_reftable_test_repo(workdir: &Path) {
    // A second plain init can switch a reftable repository back to files
    // on Git 2.56.1, leaving its placeholder HEAD unusable.
    git_success(workdir, &["init", "--ref-format=reftable", "-b", "main"]);
    configure_test_repo(workdir);
    assert_eq!(
        git_stdout(workdir, &["rev-parse", "--show-ref-format"]),
        "reftable"
    );
}

#[cfg(test)]
fn configure_test_repo(workdir: &Path) {
    gitcomet_core::test_support::git_fixture::append_config(
        workdir,
        &[
            ("core.autocrlf", "false"),
            ("core.eol", "lf"),
            ("credential.helper", ""),
            ("credential.interactive", "never"),
            ("protocol.file.allow", "always"),
            ("commit.gpgsign", "false"),
            ("user.name", "Test User"),
            ("user.email", "test@example.com"),
        ],
    );
}

#[cfg(test)]
pub(crate) fn write_file(workdir: &Path, relative: &str, contents: &str) {
    let path = workdir.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directories");
    }
    fs::write(path, contents).expect("write file");
}

/// Sets only the modification time of `path`, following symlinks: what
/// `filetime::set_file_mtime` does through std since Rust 1.99, when filetime
/// deprecated it.
#[cfg(test)]
pub(crate) fn set_file_mtime(
    path: impl AsRef<Path>,
    mtime: filetime::FileTime,
) -> std::io::Result<()> {
    fs::set_times(path, fs::FileTimes::new().set_modified(mtime.into()))
}

/// Reads only the repository's own config, as `git_command` runs git: a
/// developer's global config must not decide what a test sees.
#[cfg(test)]
pub(crate) fn open_gix(workdir: &Path) -> gix::Repository {
    crate::open::open_worktree_repo_with(workdir, gix::open::Permissions::isolated())
        .expect("open repo")
}

/// [`open_gix`], as the crate's repository.
#[cfg(test)]
pub(crate) fn open_repo(workdir: &Path) -> crate::repo::GixRepo {
    crate::repo::GixRepo::new(workdir.to_path_buf(), open_gix(workdir).into_sync())
        .expect("open native repository topology")
}

/// Small, reproducible input generator for differential tests.
#[cfg(test)]
pub(crate) struct TestRng(pub(crate) u64);

#[cfg(test)]
impl TestRng {
    pub(crate) fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 as usize) % limit
    }
}

#[cfg(test)]
pub(crate) fn git_reftable_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let available = git_output(dir.path(), &["init", "--ref-format=reftable"])
            .status
            .success();
        if !available {
            eprintln!("skipping Git cross-check: reftable is unavailable");
        }
        available
    })
}
