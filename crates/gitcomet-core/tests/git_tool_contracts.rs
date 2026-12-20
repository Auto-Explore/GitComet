use gitcomet_core::test_support::git_tool::{
    commit_all, configure_difftool_command, configure_difftool_selection,
    configure_difftool_trust_exit_code, configure_mergetool_command, configure_mergetool_selection,
    configure_mergetool_trust_exit_code, has_unmerged_entries_for_path, init_repo, output_text,
    run_git, run_git_capture, run_git_capture_with_env, run_git_with_stdin_and_env,
    setup_overlapping_conflict, write_file,
};
use std::fs;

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
