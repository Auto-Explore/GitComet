use super::script_command;
use std::path::Path;

const SCRIPT: &str = "#!/bin/sh\nprintf '%s|' \"$@\" \"$FLOW_VALUE\"\npwd\n";

fn run(workdir: &Path, script: &Path, through_sh: bool) -> String {
    let output = script_command(workdir, script, through_sh)
        .args(["one two", "three"])
        .env("FLOW_VALUE", "four")
        .current_dir(workdir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn printed_dir(stdout: &str) -> &str {
    stdout.trim_end().rsplit_once('|').unwrap().1
}

#[test]
fn test_sh_runs_the_script_with_its_arguments_and_environment_from_the_worktree_root() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("hook");
    std::fs::write(&script, SCRIPT).unwrap();

    let stdout = run(dir.path(), &script, true);

    assert!(stdout.starts_with("one two|three|four|"), "{stdout}");
    let folder = dir.path().file_name().unwrap().to_string_lossy();
    assert_eq!(printed_dir(&stdout).rsplit('/').next(), Some(&*folder));
}

#[cfg(unix)]
#[test]
fn test_unix_runs_the_script_itself() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("hook");
    gitcomet_core::test_support::script::write_executable(&script, SCRIPT);

    let stdout = run(dir.path(), &script, false);

    assert!(stdout.starts_with("one two|three|four|"), "{stdout}");
}
