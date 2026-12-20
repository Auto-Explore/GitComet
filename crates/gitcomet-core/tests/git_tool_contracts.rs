use gitcomet_core::test_support::git_tool::{
    commit_all, configure_difftool_command, configure_difftool_selection,
    configure_difftool_trust_exit_code, configure_mergetool_command, configure_mergetool_selection,
    configure_mergetool_trust_exit_code, has_unmerged_entries_for_path, init_repo, output_text,
    run_git, run_git_capture, run_git_capture_with_display, run_git_capture_with_env,
    run_git_with_stdin, run_git_with_stdin_and_env, setup_overlapping_conflict, shell_quote,
    write_file,
};
use std::fs;
use std::path::Path;
use std::process::Output;

fn is_effectively_absolute_path(value: &str) -> bool {
    if Path::new(value).is_absolute() {
        return true;
    }
    #[cfg(windows)]
    {
        // Git-for-Windows may surface temp stage paths in POSIX form such as
        // `/tmp/...` or `/c/...`; treat these as absolute for parity checks.
        value.starts_with('/')
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn run_git_expect_failure(repo: &Path, args: &[&str]) -> Output {
    let output = run_git_capture(repo, args);
    assert!(
        !output.status.success(),
        "git {:?} unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Create a mergetool command that echoes a marker to stderr and resolves
/// the conflict by copying $REMOTE to $MERGED. This simulates a successful
/// merge tool and allows tests to detect which tool was selected by checking
/// for the marker in the combined output.
fn mergetool_marker_cmd(marker: &str) -> String {
    format!("echo TOOL={marker} >&2; cat \"$REMOTE\" > \"$MERGED\"")
}

fn configure_recording_mergetool(repo: &Path, tool: &str, log_path: &Path) {
    let log_q = shell_quote(&log_path.to_string_lossy());
    let cmd = format!("printf '%s\\n' \"$MERGED\" >> {log_q}; cat \"$REMOTE\" > \"$MERGED\"");
    run_git(repo, &["config", "merge.tool", tool]);
    run_git(repo, &["config", &format!("mergetool.{tool}.cmd"), &cmd]);
    run_git(
        repo,
        &["config", &format!("mergetool.{tool}.trustExitCode"), "true"],
    );
    run_git(repo, &["config", "mergetool.prompt", "false"]);
    run_git(repo, &["config", "mergetool.keepBackup", "false"]);
}

fn configure_stage_path_recording_mergetool(repo: &Path, tool: &str) {
    let cmd = "printf '%s\\n%s\\n%s\\n' \"$BASE\" \"$LOCAL\" \"$REMOTE\" > \"$MERGED.env\"; cat \"$REMOTE\" > \"$MERGED\"";
    run_git(repo, &["config", "merge.tool", tool]);
    run_git(repo, &["config", &format!("mergetool.{tool}.cmd"), cmd]);
    run_git(
        repo,
        &["config", &format!("mergetool.{tool}.trustExitCode"), "true"],
    );
    run_git(repo, &["config", "mergetool.prompt", "false"]);
    run_git(repo, &["config", "mergetool.keepBackup", "false"]);
}

fn configure_stage_metadata_recording_mergetool(repo: &Path, tool: &str) {
    let cmd = "base_size=MISSING; if [ -n \"$BASE\" ] && [ -f \"$BASE\" ]; then base_size=$(wc -c < \"$BASE\"); fi; printf '%s\\n%s\\n%s\\nBASE_SIZE=%s\\n' \"$BASE\" \"$LOCAL\" \"$REMOTE\" \"$base_size\" > \"$MERGED.env\"; cat \"$REMOTE\" > \"$MERGED\"";
    run_git(repo, &["config", "merge.tool", tool]);
    run_git(repo, &["config", &format!("mergetool.{tool}.cmd"), cmd]);
    run_git(
        repo,
        &["config", &format!("mergetool.{tool}.trustExitCode"), "true"],
    );
    run_git(repo, &["config", "mergetool.prompt", "false"]);
    run_git(repo, &["config", "mergetool.keepBackup", "false"]);
}

fn setup_order_file_conflict(repo: &Path) {
    init_repo(repo);
    write_file(repo, "a", "start\n");
    write_file(repo, "b", "start\n");
    commit_all(repo, "start");

    run_git(repo, &["checkout", "-b", "side1"]);
    write_file(repo, "a", "side1\n");
    write_file(repo, "b", "side1\n");
    commit_all(repo, "side1 changes");

    run_git(repo, &["checkout", "main"]);
    run_git(repo, &["checkout", "-b", "side2"]);
    write_file(repo, "a", "side2\n");
    write_file(repo, "b", "side2\n");
    commit_all(repo, "side2 changes");

    run_git_expect_failure(repo, &["merge", "side1"]);
}

fn read_recorded_merge_order(log_path: &Path) -> Vec<String> {
    let raw = fs::read_to_string(log_path).expect("read merge-order log");
    raw.lines()
        .map(|line| {
            let normalized = line.strip_prefix("./").unwrap_or(line);
            Path::new(normalized)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(normalized)
                .to_string()
        })
        .collect()
}

fn read_recorded_stage_paths(repo: &Path, merged_path: &str) -> Vec<String> {
    let dump_path = repo.join(format!("{merged_path}.env"));
    let raw = fs::read_to_string(&dump_path).unwrap_or_else(|e| {
        panic!(
            "failed to read stage-path dump {}: {e}",
            dump_path.display()
        )
    });
    raw.lines().map(ToOwned::to_owned).collect()
}

#[test]
fn git_difftool_honors_tool_trust_exit_code_false() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "a.txt", "before\n");
    commit_all(repo, "base");
    write_file(repo, "a.txt", "after\n");

    configure_difftool_command(repo, "failer", "echo TOOL=failer >&2; exit 7");
    configure_difftool_trust_exit_code(repo, false);
    configure_difftool_selection(repo, "failer", None, None);

    let output = run_git_capture(repo, &["difftool", "--no-prompt", "--", "a.txt"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "expected trustExitCode=false to ignore tool failure\n{text}"
    );
}

#[test]
fn git_difftool_honors_tool_trust_exit_code_true() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "a.txt", "before\n");
    commit_all(repo, "base");
    write_file(repo, "a.txt", "after\n");

    configure_difftool_command(repo, "failer", "echo TOOL=failer >&2; exit 7");
    configure_difftool_trust_exit_code(repo, true);
    configure_difftool_selection(repo, "failer", None, None);

    let output = run_git_capture(repo, &["difftool", "--no-prompt", "--", "a.txt"]);
    let text = output_text(&output);
    assert!(
        !output.status.success(),
        "expected trustExitCode=true to propagate tool failure\n{text}"
    );
}

#[test]
fn git_difftool_trust_exit_code_flag_overrides_config() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "a.txt", "before\n");
    commit_all(repo, "base");
    write_file(repo, "a.txt", "after\n");

    configure_difftool_command(repo, "failer", "echo TOOL=failer >&2; exit 7");
    configure_difftool_trust_exit_code(repo, false);
    configure_difftool_selection(repo, "failer", None, None);

    let forced_trust = run_git_capture(
        repo,
        &[
            "difftool",
            "--no-prompt",
            "--trust-exit-code",
            "--",
            "a.txt",
        ],
    );
    let forced_trust_text = output_text(&forced_trust);
    assert!(
        !forced_trust.status.success(),
        "expected --trust-exit-code to force failure propagation\n{forced_trust_text}"
    );

    configure_difftool_trust_exit_code(repo, true);
    let forced_no_trust = run_git_capture(
        repo,
        &[
            "difftool",
            "--no-prompt",
            "--no-trust-exit-code",
            "--",
            "a.txt",
        ],
    );
    let forced_no_trust_text = output_text(&forced_no_trust);
    assert!(
        forced_no_trust.status.success(),
        "expected --no-trust-exit-code to ignore failure\n{forced_no_trust_text}"
    );
}

#[test]
fn git_difftool_absent_tool_reports_cmd_not_set_error() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "a.txt", "before\n");
    commit_all(repo, "base");

    write_file(repo, "a.txt", "after\n");
    run_git(repo, &["config", "difftool.prompt", "false"]);

    let output = run_git_capture(
        repo,
        &["difftool", "--no-prompt", "--tool", "absent", "--", "a.txt"],
    );
    let text = output_text(&output);
    let text_lower = text.to_ascii_lowercase();
    assert!(
        !output.status.success(),
        "expected git difftool --tool absent to fail\n{text}"
    );
    assert!(
        text_lower.contains("absent")
            && (text_lower.contains("cmd not set")
                || text_lower.contains("unknown merge tool")
                || text_lower.contains("unknown diff tool")
                || text_lower.contains("unknown difftool")
                || text_lower.contains("no known")
                || text_lower.contains("not available")),
        "expected absent-tool configuration error text\n{text}"
    );
}

#[test]
fn git_mergetool_custom_cmd_copies_remote_to_merged() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);

    let tool = "customcopy";
    configure_mergetool_selection(repo, tool, None, None);
    configure_mergetool_command(repo, tool, "cat \"$REMOTE\" > \"$MERGED\"");
    configure_mergetool_trust_exit_code(repo, tool, true);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "expected custom mergetool command to resolve conflict\n{text}"
    );

    let merged = fs::read_to_string(repo.join("file.txt")).unwrap();
    assert_eq!(
        merged, "aaa\nREMOTE\nccc\n",
        "expected custom command to copy REMOTE into MERGED\n{text}"
    );

    let unmerged = run_git_capture(repo, &["ls-files", "-u"]);
    assert!(
        unmerged.stdout.is_empty(),
        "expected no unmerged index entries after custom command\n{}",
        output_text(&unmerged)
    );
}

#[test]
fn git_mergetool_add_add_provides_empty_base_stage_file() {
    // Portability parity with git t7610 "no-base file":
    // for add/add conflicts, the tool should still receive a BASE stage path
    // and report it as an empty stage file (size 0).
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "README", "init\n");
    commit_all(repo, "initial");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "new_file.txt", "added by remote\n");
    commit_all(repo, "feature: add new_file");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "new_file.txt", "added by local\n");
    commit_all(repo, "main: add new_file");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected add/add merge conflict");

    configure_stage_metadata_recording_mergetool(repo, "recorder");

    let output = run_git_capture(repo, &["mergetool", "--no-prompt"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "expected git mergetool to resolve add/add conflict\n{text}"
    );

    let dump = fs::read_to_string(repo.join("new_file.txt.env"))
        .expect("read add/add stage metadata dump");
    let lines: Vec<&str> = dump.lines().collect();
    assert!(lines.len() >= 4, "expected stage metadata dump\n{text}");

    let base_var = lines[0].to_string();
    assert!(
        !base_var.is_empty(),
        "expected BASE to be a stage file path, got empty value\n{text}"
    );
    assert!(
        base_var.contains("_BASE_"),
        "expected BASE stage filename marker in path, got: {base_var}\n{text}"
    );

    let local_var = lines[1];
    let remote_var = lines[2];
    assert!(
        !local_var.is_empty() && !remote_var.is_empty(),
        "expected LOCAL/REMOTE stage paths to be non-empty\n{text}"
    );

    let base_size_line = lines
        .iter()
        .find(|line| line.starts_with("BASE_SIZE="))
        .copied()
        .unwrap_or("BASE_SIZE=MISSING");
    let base_size = base_size_line
        .strip_prefix("BASE_SIZE=")
        .map(str::trim)
        .and_then(|value| value.parse::<u64>().ok());
    assert!(
        base_size == Some(0),
        "expected add/add BASE stage file size to be 0, got {base_size_line}\n{text}\n{dump}"
    );
}

#[test]
fn git_mergetool_no_trust_exit_code_unchanged_output_stays_unresolved() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_mergetool_selection(repo, "fake", None, None);
    configure_mergetool_command(repo, "fake", "echo TOOL=fake >&2; :");
    configure_mergetool_trust_exit_code(repo, "fake", false);

    let original = fs::read(repo.join("file.txt")).unwrap();
    // --no-prompt suppresses the launch prompt, but Git still asks whether an
    // unchanged merge succeeded. Supply a real pipe with an explicit refusal
    // instead of relying on the Windows shell's handling of a null stdin.
    let output = run_git_with_stdin_and_env(
        repo,
        &["mergetool", "--no-prompt", "--tool", "fake"],
        "n\n",
        &[("GIT_TRACE", "1"), ("GIT_TRACE2", "1")],
    );
    let text = output_text(&output);

    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line == "TOOL=fake"),
        "git mergetool stopped before the fake tool ran (status: {})\n{text}",
        output.status
    );
    assert!(
        !output.status.success(),
        "expected git mergetool to fail when trustExitCode=false and output is unchanged (status: {})\n{text}",
        output.status
    );
    assert!(
        text.contains("seems unchanged"),
        "expected unchanged-output warning in git output\n{text}"
    );
    assert!(
        text.contains("Was the merge successful"),
        "expected no-trust follow-up prompt in git output\n{text}"
    );
    assert_eq!(
        fs::read(repo.join("file.txt")).unwrap(),
        original,
        "expected the unresolved merge contents to be preserved\n{text}"
    );

    let merged = fs::read_to_string(repo.join("file.txt")).unwrap();
    assert!(
        merged.contains("<<<<<<<"),
        "expected conflict markers to remain when fake tool leaves output unchanged\nmerged:\n{merged}\n{text}"
    );

    let status = run_git_capture(repo, &["status", "--porcelain"]);
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_text.contains("UU") || status_text.contains("AA"),
        "expected unresolved conflict after unchanged fake tool output\nstatus:\n{status_text}\n{text}"
    );
}

#[test]
fn git_mergetool_no_trust_exit_code_changed_output_resolves_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_mergetool_selection(repo, "fake", None, None);
    configure_mergetool_command(
        repo,
        "fake",
        // Use an explicit success exit so behavior does not depend on Git's
        // trustExitCode=false handling for non-zero tool exits.
        //
        // With trustExitCode=false, upstream git-mergetool does not compare
        // file contents. It checks whether MERGED is newer than BACKUP using
        // `test -nt`. On some platforms/runners this can be same-tick and
        // falsely report "seems unchanged" even after writing new content.
        "echo TOOL=fake >&2; cat \"$REMOTE\" > \"$MERGED\"; sleep 1; touch \"$MERGED\"; exit 0",
    );
    configure_mergetool_trust_exit_code(repo, "fake", false);

    // Capture Git's setup commands as well as the tool output: an early shell
    // failure can otherwise report only "Merging: file.txt", hiding whether
    // the tool ran at all. Successful tests keep this trace captured.
    let output = run_git_capture_with_env(
        repo,
        &["mergetool", "--no-prompt", "--tool", "fake"],
        &[("GIT_TRACE", "1"), ("GIT_TRACE2", "1")],
    );
    let text = output_text(&output);

    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line == "TOOL=fake"),
        "git mergetool stopped before the fake tool ran (status: {})\n{text}",
        output.status
    );
    assert!(
        output.status.success(),
        "expected git mergetool to accept changed output when trustExitCode=false (status: {})\n{text}",
        output.status
    );
    assert!(
        !text.contains("Was the merge successful"),
        "did not expect no-trust prompt when fake tool changed MERGED\n{text}"
    );

    let merged = fs::read_to_string(repo.join("file.txt")).unwrap();
    assert_eq!(merged, "aaa\nREMOTE\nccc\n");

    let status = run_git_capture(repo, &["status", "--porcelain"]);
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        !status_text.contains("UU") && !status_text.contains("AA"),
        "expected conflict to be cleared after fake tool changed output\nstatus:\n{status_text}\n{text}"
    );
}

#[test]
fn git_mergetool_trust_exit_code_deleted_output_resolves_conflict() {
    // External tools can resolve by deleting MERGED (e.g. remove file outcome).
    // With trustExitCode=true, git should accept exit-code success, clear the
    // conflict, and stage file deletion.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_mergetool_selection(repo, "fake", None, None);
    configure_mergetool_command(repo, "fake", "rm -f \"$MERGED\"; exit 0");
    configure_mergetool_trust_exit_code(repo, "fake", true);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "fake"]);
    let text = output_text(&output);

    assert!(
        output.status.success(),
        "expected git mergetool to accept deleted output when trustExitCode=true\n{text}"
    );
    assert!(
        !text.contains("Was the merge successful"),
        "did not expect no-trust prompt when trustExitCode=true\n{text}"
    );
    assert!(
        !repo.join("file.txt").exists(),
        "expected MERGED path to be deleted by fake tool\n{text}"
    );
    assert!(
        !has_unmerged_entries_for_path(repo, "file.txt"),
        "expected no unmerged entries after delete-output resolution\n{text}"
    );

    let status = run_git_capture(repo, &["status", "--porcelain"]);
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_text
            .lines()
            .any(|line| line.starts_with("D ") && line.ends_with("file.txt")),
        "expected staged deletion after delete-output resolution\nstatus:\n{status_text}\n{text}"
    );
}

#[test]
fn git_mergetool_no_trust_exit_code_deleted_output_prompts_and_stays_unresolved() {
    // With trustExitCode=false, upstream git does not treat deleted MERGED as
    // a changed-resolution signal in this flow: it restores backup content,
    // prompts, and leaves the conflict unresolved.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_mergetool_selection(repo, "fake", None, None);
    configure_mergetool_command(repo, "fake", "rm -f \"$MERGED\"; exit 1");
    configure_mergetool_trust_exit_code(repo, "fake", false);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "fake"]);
    let text = output_text(&output);

    assert!(
        !output.status.success(),
        "expected git mergetool to fail for delete-output with trustExitCode=false\n{text}"
    );
    assert!(
        text.contains("seems unchanged"),
        "expected unchanged-output warning in git output\n{text}"
    );
    assert!(
        text.contains("Was the merge successful"),
        "expected no-trust follow-up prompt in git output\n{text}"
    );
    assert!(
        repo.join("file.txt").exists(),
        "expected MERGED path to be restored by git after failed run\n{text}"
    );

    let merged = fs::read_to_string(repo.join("file.txt")).unwrap();
    assert!(
        merged.contains("<<<<<<<"),
        "expected conflict markers to remain after failed delete-output run\nmerged:\n{merged}\n{text}"
    );

    assert!(
        has_unmerged_entries_for_path(repo, "file.txt"),
        "expected unmerged entries to remain after failed delete-output run\n{text}"
    );

    let status = run_git_capture(repo, &["status", "--porcelain"]);
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_text.contains("UU") || status_text.contains("AA"),
        "expected unresolved conflict after failed delete-output run\nstatus:\n{status_text}\n{text}"
    );
}

#[test]
fn git_mergetool_pathspec_resolves_only_selected_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "alpha.txt", "base alpha\n");
    write_file(repo, "beta.txt", "base beta\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "alpha.txt", "remote alpha\n");
    write_file(repo, "beta.txt", "remote beta\n");
    commit_all(repo, "feature: change both");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "alpha.txt", "local alpha\n");
    write_file(repo, "beta.txt", "local beta\n");
    commit_all(repo, "main: change both");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    configure_mergetool_selection(repo, "fake", None, None);
    configure_mergetool_command(
        repo,
        "fake",
        "echo TOOL=fake >&2; cat \"$REMOTE\" > \"$MERGED\"",
    );
    configure_mergetool_trust_exit_code(repo, "fake", true);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--", "alpha.txt"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "expected pathspec-targeted mergetool run to succeed\n{text}"
    );
    assert!(
        text.contains("TOOL=fake"),
        "expected fake tool invocation marker\n{text}"
    );

    let alpha = fs::read_to_string(repo.join("alpha.txt")).unwrap();
    let beta = fs::read_to_string(repo.join("beta.txt")).unwrap();
    assert_eq!(
        alpha, "remote alpha\n",
        "expected selected path to be resolved using fake tool"
    );
    assert!(
        beta.contains("<<<<<<<") && beta.contains("local beta") && beta.contains("remote beta"),
        "expected non-selected conflicted path to remain unresolved\nbeta:\n{beta}\n{text}"
    );

    let unmerged = run_git_capture(repo, &["ls-files", "-u"]);
    let unmerged_text = String::from_utf8_lossy(&unmerged.stdout);
    assert!(
        !unmerged_text.contains("alpha.txt"),
        "expected selected path to be resolved in index\n{unmerged_text}"
    );
    assert!(
        unmerged_text.contains("beta.txt"),
        "expected non-selected path to remain unmerged\n{unmerged_text}"
    );
}

#[test]
fn git_mergetool_write_to_temp_true_uses_absolute_stage_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_stage_path_recording_mergetool(repo, "stagepaths");
    run_git(repo, &["config", "mergetool.writeToTemp", "true"]);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "stagepaths"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "git mergetool failed for writeToTemp=true\n{text}"
    );

    let vars = read_recorded_stage_paths(repo, "file.txt");
    assert_eq!(
        vars.len(),
        3,
        "expected BASE/LOCAL/REMOTE stage paths\n{text}"
    );
    for var in vars {
        assert!(
            is_effectively_absolute_path(&var),
            "writeToTemp=true should provide absolute stage paths, got: {var}\n{text}"
        );
        assert!(
            !var.starts_with("./"),
            "writeToTemp=true should not use ./-prefixed stage paths, got: {var}\n{text}"
        );
    }
}

#[test]
fn git_mergetool_write_to_temp_false_uses_workdir_prefixed_stage_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);
    configure_stage_path_recording_mergetool(repo, "stagepaths");
    run_git(repo, &["config", "mergetool.writeToTemp", "false"]);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "stagepaths"]);
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "git mergetool failed for writeToTemp=false\n{text}"
    );

    let vars = read_recorded_stage_paths(repo, "file.txt");
    assert_eq!(
        vars.len(),
        3,
        "expected BASE/LOCAL/REMOTE stage paths\n{text}"
    );
    for var in vars {
        assert!(
            var.starts_with("./"),
            "writeToTemp=false should provide ./-prefixed stage paths, got: {var}\n{text}"
        );
    }
}

#[test]
fn git_mergetool_honors_diff_order_file_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_order_file_conflict(repo);
    write_file(repo, "order-file", "b\na\n");
    run_git(repo, &["config", "diff.orderFile", "order-file"]);

    let order_log = repo.join(".mergetool-order.log");
    configure_recording_mergetool(repo, "ordercheck", &order_log);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "ordercheck"]);
    let text = output_text(&output);
    assert!(output.status.success(), "git mergetool failed\n{text}");

    let order = read_recorded_merge_order(&order_log);
    assert_eq!(order, vec!["b", "a"], "unexpected merge order\n{text}");
}

#[test]
fn git_mergetool_o_flag_overrides_diff_order_file() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_order_file_conflict(repo);
    write_file(repo, "order-file", "b\na\n");
    write_file(repo, "cli-order-file", "a\nb\n");
    run_git(repo, &["config", "diff.orderFile", "order-file"]);

    let order_log = repo.join(".mergetool-order.log");
    configure_recording_mergetool(repo, "ordercheck", &order_log);

    let output = run_git_capture(
        repo,
        &[
            "mergetool",
            "-Ocli-order-file",
            "--no-prompt",
            "--tool",
            "ordercheck",
        ],
    );
    let text = output_text(&output);
    assert!(
        output.status.success(),
        "git mergetool with -O override failed\n{text}"
    );

    let order = read_recorded_merge_order(&order_log);
    assert_eq!(order, vec!["a", "b"], "unexpected merge order\n{text}");
}

#[test]
fn git_mergetool_gui_default_auto_prefers_gui_tool_when_display_set() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    // Configure two tools with distinct markers.
    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("auto"));

    // With DISPLAY set, guiDefault=auto should select the GUI tool.
    let output = run_git_capture_with_display(repo, &["mergetool", "--no-prompt"], Some(":99"));
    let text = output_text(&output);
    assert!(
        text.contains("TOOL=gui"),
        "expected gui tool selection with DISPLAY set\n{text}"
    );
}

#[test]
fn git_mergetool_gui_default_auto_prefers_cli_tool_without_display() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("auto"));

    // Without DISPLAY, guiDefault=auto should select the CLI tool.
    let output = run_git_capture_with_display(repo, &["mergetool", "--no-prompt"], None);
    let text = output_text(&output);
    assert!(
        text.contains("TOOL=cli"),
        "expected cli tool selection without DISPLAY\n{text}"
    );
}

#[test]
fn git_mergetool_gui_default_true_prefers_gui_tool_without_display() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("true"));

    let output = run_git_capture_with_display(repo, &["mergetool", "--no-prompt"], None);
    let text = output_text(&output);
    assert!(output.status.success(), "git mergetool failed\n{text}");
    assert!(
        text.contains("TOOL=gui"),
        "expected gui tool selection when guiDefault=true\n{text}"
    );
}

#[test]
fn git_mergetool_gui_default_false_prefers_cli_tool_with_display() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("false"));

    let output = run_git_capture_with_display(repo, &["mergetool", "--no-prompt"], Some(":99"));
    let text = output_text(&output);
    assert!(output.status.success(), "git mergetool failed\n{text}");
    assert!(
        text.contains("TOOL=cli"),
        "expected regular tool selection when guiDefault=false\n{text}"
    );
}

#[test]
fn git_mergetool_gui_flag_overrides_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    // guiDefault=false, but --gui flag should override.
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("false"));

    let output = run_git_capture_with_display(repo, &["mergetool", "--gui", "--no-prompt"], None);
    let text = output_text(&output);
    assert!(
        text.contains("TOOL=gui"),
        "expected --gui to force gui tool selection\n{text}"
    );
}

#[test]
fn git_mergetool_no_gui_flag_overrides_gui_default_true() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    configure_mergetool_command(repo, "gui", &mergetool_marker_cmd("gui"));
    configure_mergetool_trust_exit_code(repo, "gui", true);
    // guiDefault=true, but --no-gui flag should override.
    configure_mergetool_selection(repo, "cli", Some("gui"), Some("true"));

    let output =
        run_git_capture_with_display(repo, &["mergetool", "--no-gui", "--no-prompt"], Some(":99"));
    let text = output_text(&output);
    assert!(
        text.contains("TOOL=cli"),
        "expected --no-gui to force regular tool selection\n{text}"
    );
}

#[test]
fn git_mergetool_gui_fallback_when_no_guitool_configured() {
    // When --gui is specified but no merge.guitool is configured,
    // git falls back to merge.tool.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    // Only merge.tool set, no merge.guitool.
    configure_mergetool_selection(repo, "cli", None, None);

    let output =
        run_git_capture_with_display(repo, &["mergetool", "--gui", "--no-prompt"], Some(":99"));
    let text = output_text(&output);
    // Git falls back to merge.tool when no guitool is configured.
    assert!(
        text.contains("TOOL=cli"),
        "expected fallback to merge.tool when no guitool configured\n{text}"
    );
}

#[test]
fn git_mergetool_gui_default_true_fallback_when_no_guitool_configured() {
    // Even with guiDefault=true, git mergetool should fall back to merge.tool
    // if no merge.guitool is configured.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    setup_overlapping_conflict(repo);

    configure_mergetool_command(repo, "cli", &mergetool_marker_cmd("cli"));
    configure_mergetool_trust_exit_code(repo, "cli", true);
    // Only merge.tool set, no merge.guitool — but guiDefault=true.
    configure_mergetool_selection(repo, "cli", None, Some("true"));

    let output = run_git_capture_with_display(repo, &["mergetool", "--no-prompt"], Some(":99"));
    let text = output_text(&output);
    assert!(
        text.contains("TOOL=cli"),
        "expected fallback to merge.tool with guiDefault=true and no merge.guitool\n{text}"
    );
}

#[test]
fn git_mergetool_nonexistent_tool_reports_error() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let output = run_git_capture(repo, &["merge", "feature"]);
    assert!(!output.status.success(), "expected merge conflict");

    // Configure a tool that points to a nonexistent command.
    run_git(repo, &["config", "merge.tool", "nonexistent_tool_xyz"]);
    run_git(
        repo,
        &[
            "config",
            "mergetool.nonexistent_tool_xyz.cmd",
            "/absolutely/nonexistent/binary --merge",
        ],
    );
    run_git(
        repo,
        &[
            "config",
            "mergetool.nonexistent_tool_xyz.trustExitCode",
            "true",
        ],
    );
    run_git(repo, &["config", "mergetool.prompt", "false"]);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt"]);
    let text = output_text(&output);

    // Git should report failure when the tool command fails to execute.
    assert!(
        !output.status.success(),
        "expected git mergetool to fail with nonexistent tool\n{text}"
    );
}

#[test]
fn git_mergetool_absent_tool_reports_cmd_not_set_error() {
    // Portability parity with git t7610: explicit --tool=<name> without a
    // configured mergetool.<name>.cmd should fail with actionable text.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "file.txt", "base\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    write_file(repo, "file.txt", "remote\n");
    commit_all(repo, "feature change");

    run_git(repo, &["checkout", "main"]);
    write_file(repo, "file.txt", "local\n");
    commit_all(repo, "main change");

    let merge_output = run_git_capture(repo, &["merge", "feature"]);
    assert!(
        !merge_output.status.success(),
        "expected merge conflict before mergetool"
    );

    run_git(repo, &["config", "mergetool.prompt", "false"]);
    let output = run_git_capture(repo, &["mergetool", "--no-prompt", "--tool", "absent"]);
    let text = output_text(&output);
    let text_lower = text.to_ascii_lowercase();

    assert!(
        !output.status.success(),
        "expected git mergetool --tool absent to fail\n{text}"
    );
    let absent_diag = text_lower.contains("absent")
        || text_lower.contains("cmd not set")
        || text_lower.contains("unknown merge tool")
        || text_lower.contains("unknown mergetool")
        || text_lower.contains("no known")
        || text_lower.contains("not available");
    assert!(
        absent_diag || has_unmerged_entries_for_path(repo, "file.txt"),
        "expected missing-tool diagnostics or unresolved conflict to remain\n{text}"
    );
}

#[test]
fn git_mergetool_delete_delete_conflict_handling() {
    // When both branches delete the same file, git mergetool handles
    // this without invoking the external tool. The file just needs to
    // be staged as deleted.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);
    write_file(repo, "to_delete.txt", "content\n");
    write_file(repo, "keep.txt", "kept\n");
    commit_all(repo, "base");

    run_git(repo, &["checkout", "-b", "feature"]);
    run_git(repo, &["rm", "to_delete.txt"]);
    // Also modify keep.txt to create a real merge (not fast-forward).
    write_file(repo, "keep.txt", "feature version\n");
    commit_all(repo, "feature: delete file and modify keep");

    run_git(repo, &["checkout", "main"]);
    run_git(repo, &["rm", "to_delete.txt"]);
    write_file(repo, "keep.txt", "main version\n");
    commit_all(repo, "main: delete file and modify keep");

    let merge_output = run_git_capture(repo, &["merge", "feature"]);
    // Depending on git version, both-deleted might auto-resolve or conflict.
    // If the merge succeeds (both-deleted auto-resolved), skip the mergetool test.
    if merge_output.status.success() {
        // Both-deleted auto-resolved by git — verify file is gone.
        assert!(
            !repo.join("to_delete.txt").exists(),
            "expected deleted file to stay deleted after merge"
        );
        return;
    }

    // Configure mergetool and attempt to resolve.
    configure_mergetool_command(repo, "gitcomet", &mergetool_marker_cmd("gitcomet"));
    configure_mergetool_trust_exit_code(repo, "gitcomet", true);
    configure_mergetool_selection(repo, "gitcomet", None, None);

    let output = run_git_capture(repo, &["mergetool", "--no-prompt"]);
    let _text = output_text(&output);

    // After mergetool, the deleted file should not exist in the working tree.
    // Git handles delete/delete internally (may prompt for d/m/a choices,
    // or auto-resolve when both sides agree on deletion).
    assert!(
        !repo.join("to_delete.txt").exists(),
        "expected both-deleted file to be removed after mergetool"
    );
}

#[test]
fn git_mergetool_keep_backup_delete_delete_no_errors() {
    // Parity with git t7610: "mergetool produces no errors when keepBackup is used"
    //
    // When both branches rename a file from the same path to different
    // destinations, git sees a delete/delete conflict at the original path.
    // With keepBackup=true, resolving via "d" (delete) should produce NO
    // errors on stderr and the original directory should be cleaned up.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();

    init_repo(repo);

    // Create a file inside a nested directory: a/a/file.txt
    fs::create_dir_all(repo.join("a/a")).unwrap();
    write_file(repo, "a/a/file.txt", "one\ntwo\n3\n4\n");
    commit_all(repo, "base file");

    // Branch move-to-b: rename a/a/file.txt -> b/b/file.txt (with edit)
    run_git(repo, &["checkout", "-b", "move-to-b"]);
    fs::create_dir_all(repo.join("b/b")).unwrap();
    run_git(repo, &["mv", "a/a/file.txt", "b/b/file.txt"]);
    write_file(repo, "b/b/file.txt", "one\ntwo\n4\n");
    commit_all(repo, "move to b");

    // Branch move-to-c: rename a/a/file.txt -> c/c/file.txt (with edit)
    run_git(repo, &["checkout", "main"]);
    run_git(repo, &["checkout", "-b", "move-to-c"]);
    fs::create_dir_all(repo.join("c/c")).unwrap();
    run_git(repo, &["mv", "a/a/file.txt", "c/c/file.txt"]);
    write_file(repo, "c/c/file.txt", "one\ntwo\n3\n");
    commit_all(repo, "move to c");

    // Merge move-to-b into move-to-c → creates delete/delete at a/a/file.txt
    let merge_output = run_git_capture(repo, &["merge", "move-to-b"]);
    if merge_output.status.success() {
        // Git auto-resolved the rename/rename — skip this test.
        return;
    }

    // Configure mergetool with keepBackup=true (the setting under test).
    configure_mergetool_command(repo, "gitcomet", &mergetool_marker_cmd("gitcomet"));
    configure_mergetool_trust_exit_code(repo, "gitcomet", true);
    run_git(repo, &["config", "merge.tool", "gitcomet"]);
    run_git(repo, &["config", "mergetool.prompt", "false"]);
    run_git(repo, &["config", "mergetool.keepBackup", "true"]);

    // Resolve with "d" (delete) for the delete/delete conflict at the
    // original path, and "d" again for any rename/rename prompts git may
    // present. Pipe enough answers for all prompts git may ask.
    let output = run_git_with_stdin(repo, &["mergetool", "--no-prompt"], "d\nd\nd\nd\n");

    // Key assertion: stderr must be empty (no errors from keepBackup
    // interacting with delete/delete cleanup).
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Filter out git's own informational messages (e.g. "Merging:") —
    // only assert that no error lines are present.
    let error_lines: Vec<&str> = stderr
        .lines()
        .filter(|line| {
            let l = line.trim();
            // Skip empty lines and known git informational output.
            !l.is_empty()
                && !l.starts_with("Merging")
                && !l.starts_with("Normal merge")
                && !l.starts_with("Deleted merge")
                && !l.starts_with("TOOL=")
        })
        .collect();
    assert!(
        error_lines.is_empty(),
        "expected no errors on stderr with keepBackup=true for delete/delete conflict\nstderr lines: {error_lines:?}\nfull stderr:\n{stderr}"
    );

    // The original directory "a" should have been cleaned up.
    // (Git removes it when the file inside is deleted.)
    assert!(
        !repo.join("a/a/file.txt").exists(),
        "expected original file a/a/file.txt to be gone after delete resolution"
    );
}
