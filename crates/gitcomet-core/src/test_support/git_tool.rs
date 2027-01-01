use super::git_fixture::{
    FixtureTimer, LinearCommit, append_config, apply_isolated_git_config_env, git_command,
    import_linear_history, init_repository,
};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn tool_command() -> Command {
    let mut cmd = git_command();
    apply_isolated_git_config_env(&mut cmd);
    cmd.env("GIT_ALLOW_PROTOCOL", "file");
    cmd
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

pub fn run_git(repo: &Path, args: &[&str]) {
    let output = run_git_capture(repo, args);
    assert!(
        output.status.success(),
        "git {:?} failed\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn run_git_capture(repo: &Path, args: &[&str]) -> Output {
    run_git_capture_with_env(repo, args, &[])
}

pub fn run_git_capture_with_env(repo: &Path, args: &[&str], env_vars: &[(&str, &str)]) -> Output {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    let mut cmd = tool_command();
    cmd.arg("-C").arg(repo).args(args);
    for (key, value) in env_vars {
        cmd.env(key, value);
    }
    cmd.output().expect("git command to run")
}

pub fn run_git_capture_in(cwd: &Path, args: &[&str]) -> Output {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    let mut cmd = tool_command();
    cmd.current_dir(cwd)
        .args(args)
        .output()
        .expect("git command to run")
}

pub fn run_git_capture_with_display(repo: &Path, args: &[&str], display: Option<&str>) -> Output {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    let mut cmd = tool_command();
    cmd.arg("-C").arg(repo).args(args);
    if let Some(display) = display {
        cmd.env("DISPLAY", display);
    } else {
        cmd.env_remove("DISPLAY");
    }
    cmd.output().expect("git command to run")
}

pub fn run_git_with_stdin(repo: &Path, args: &[&str], stdin_text: &str) -> Output {
    run_git_with_stdin_and_env(repo, args, stdin_text, &[])
}

pub fn run_git_with_stdin_and_env(
    repo: &Path,
    args: &[&str],
    stdin_text: &str,
    env_vars: &[(&str, &str)],
) -> Output {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    let mut cmd = tool_command();
    for (key, value) in env_vars {
        cmd.env(key, value);
    }
    cmd.arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("git command to spawn");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_text.as_bytes());
    }
    child.wait_with_output().expect("git command to complete")
}

pub fn write_file(repo: &Path, rel: &str, contents: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directories");
    }
    fs::write(path, contents).expect("write file");
}

pub fn init_repo(repo: &Path) {
    init_repository(repo, |repo| {
        run_git(repo, &["init", "-b", "main"]);
        append_config(
            repo,
            &[
                ("user.email", "you@example.com"),
                ("user.name", "You"),
                ("commit.gpgsign", "false"),
            ],
        );
    });
}

pub fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "-A"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", message],
    );
}

pub fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

// These tool registrations are initial values in fresh fixture repositories.
// Tests that change an existing setting still use git config to replace it.
pub fn configure_difftool_command(repo: &Path, tool: &str, cmd: &str) {
    let cmd_key = format!("difftool.{tool}.cmd");
    append_config(repo, &[(&cmd_key, cmd)]);
}

pub fn configure_difftool_trust_exit_code(repo: &Path, trust_exit_code: bool) {
    run_git(
        repo,
        &[
            "config",
            "difftool.trustExitCode",
            if trust_exit_code { "true" } else { "false" },
        ],
    );
}

pub fn configure_difftool_selection(
    repo: &Path,
    diff_tool: &str,
    diff_guitool: Option<&str>,
    gui_default: Option<&str>,
) {
    let mut settings = vec![("diff.tool", diff_tool), ("difftool.prompt", "false")];
    if let Some(gui_tool) = diff_guitool {
        settings.push(("diff.guitool", gui_tool));
    }
    if let Some(gui_default) = gui_default {
        settings.push(("difftool.guiDefault", gui_default));
    }
    append_config(repo, &settings);
}

pub fn configure_mergetool_command(repo: &Path, tool: &str, cmd: &str) {
    let cmd_key = format!("mergetool.{tool}.cmd");
    append_config(repo, &[(&cmd_key, cmd)]);
}

pub fn configure_mergetool_trust_exit_code(repo: &Path, tool: &str, trust: bool) {
    let key = format!("mergetool.{tool}.trustExitCode");
    append_config(repo, &[(&key, if trust { "true" } else { "false" })]);
}

pub fn configure_mergetool_selection(
    repo: &Path,
    merge_tool: &str,
    merge_guitool: Option<&str>,
    gui_default: Option<&str>,
) {
    let mut settings = vec![("merge.tool", merge_tool), ("mergetool.prompt", "false")];
    if let Some(gui_tool) = merge_guitool {
        settings.push(("merge.guitool", gui_tool));
    }
    if let Some(gui_default) = gui_default {
        settings.push(("mergetool.guiDefault", gui_default));
    }
    settings.push(("mergetool.keepBackup", "false"));
    append_config(repo, &settings);
}

pub fn has_unmerged_entries_for_path(repo: &Path, path: &str) -> bool {
    let output = run_git_capture(repo, &["ls-files", "-u", "--", path]);
    assert!(
        output.status.success(),
        "git ls-files failed\n{}",
        output_text(&output)
    );
    !output.stdout.is_empty()
}

/// Git's t7610 rename/rename scenario. The two sides move the same file
/// to different destinations, leaving only stage 1 at the original path.
pub fn setup_delete_delete_rename_conflict(repo: &Path) {
    init_repo(repo);
    let original = "a/a/file.txt";
    write_file(repo, original, "one\ntwo\n3\n4\n");
    commit_all(repo, "base file");

    for (branch, path, text) in [
        ("move-to-b", "b/b/file.txt", "one\ntwo\n4\n"),
        ("move-to-c", "c/c/file.txt", "one\ntwo\n3\n"),
    ] {
        run_git(repo, &["checkout", "-b", branch, "main"]);
        fs::remove_file(repo.join(original)).unwrap();
        write_file(repo, path, text);
        commit_all(repo, branch);
    }

    let merge = run_git_capture(repo, &["merge", "move-to-b"]);
    assert_eq!(merge.status.code(), Some(1), "{}", output_text(&merge));
    let state = run_git_capture(repo, &["status", "--porcelain=v1", "--", original]);
    assert!(state.status.success(), "{}", output_text(&state));
    assert_eq!(
        String::from_utf8_lossy(&state.stdout).trim_end(),
        "DD a/a/file.txt",
        "expected delete/delete at {original} after merge: {}",
        output_text(&merge)
    );
}

/// Create a repo with a genuine merge conflict (overlapping changes).
pub fn setup_overlapping_conflict(repo: &Path) {
    let _timer = FixtureTimer::new("setup", "overlapping-conflict");
    let path = "file.txt";
    init_repo(repo);
    import_conflict_base_and_theirs(repo, path, "aaa\nREMOTE\nccc\n", "feature: change line 2");
    write_file(repo, path, "aaa\nLOCAL\nccc\n");
    commit_all(repo, "main: change line 2");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(
        output.status.code() == Some(1) && has_unmerged_entries_for_path(repo, path),
        "expected an unresolved merge of {path}, got {}\n{}",
        output.status,
        output_text(&output)
    );
}

pub fn import_conflict_base_and_theirs(repo: &Path, path: &str, theirs: &str, message: &str) {
    let mut command = tool_command();
    command.arg("-C").arg(repo);
    import_linear_history(
        &mut command,
        "feature",
        [
            LinearCommit {
                author: "You <you@example.com>",
                timestamp: 1_600_000_000,
                message: "base",
                path,
                contents: "aaa\nbbb\nccc\n",
            },
            LinearCommit {
                author: "You <you@example.com>",
                timestamp: 1_600_000_001,
                message,
                path,
                contents: theirs,
            },
        ],
    );
    run_git(repo, &["checkout", "-B", "main", "feature^"]);
}
