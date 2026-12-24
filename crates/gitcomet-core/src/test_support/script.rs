use std::path::Path;

/// Writes a script Git would run: executable on Unix; on Windows Git runs
/// any file in the hooks directory.
///
/// On Unix a child process does the writing. If the test process held the
/// script open for writing, a test forking on another thread would hand that
/// descriptor to its child until the child execs, and running the script in
/// that window fails with ETXTBSY ("Text file busy").
/// https://github.com/rust-lang/rust/issues/114554
pub fn write_executable(path: &Path, text: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        run_writer(
            std::process::Command::new("/bin/sh")
                .args(["-c", "printf '%s' \"$2\" > \"$1\"", "write-test-script"])
                .arg(path)
                .arg(text),
        );
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make test script executable");
    }
    #[cfg(not(unix))]
    std::fs::write(path, text).expect("write test script");
}

/// Copies a program the test then runs. On Unix a child process does the
/// copying, for the reason given at [`write_executable`].
pub fn copy_executable(from: &Path, to: &Path) {
    #[cfg(unix)]
    run_writer(std::process::Command::new("cp").arg(from).arg(to));
    #[cfg(not(unix))]
    std::fs::copy(from, to)
        .map(|_| ())
        .expect("copy test program");
}

#[cfg(unix)]
fn run_writer(command: &mut std::process::Command) {
    let output = command.output().expect("run the test file writer");
    assert!(
        output.status.success(),
        "test file writer failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn install_hook(repo: &Path, name: &str, script: &str) {
    write_executable(&repo.join(".git").join("hooks").join(name), script);
}
