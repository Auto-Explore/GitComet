use crate::git_cli::git_stdout;
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

fn repository(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).expect("create fixture repository");
    git_stdout(&path, &["init", "-b", "main"]);
    git_stdout(&path, &["config", "user.name", "Test"]);
    git_stdout(&path, &["config", "user.email", "test@example.com"]);
    git_stdout(&path, &["config", "commit.gpgsign", "false"]);
    path
}

fn commit(repo: &Path, contents: &str) -> String {
    fs::write(repo.join("file.txt"), contents).expect("write fixture file");
    git_stdout(repo, &["add", "file.txt"]);
    git_stdout(repo, &["commit", "-m", contents]);
    git_stdout(repo, &["rev-parse", "HEAD"])
}

fn remote_url(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        format!("file:///{normalized}")
    } else {
        normalized
    }
}

#[test]
fn background_fetch_leaves_skipped_remotes_alone() {
    let root = tempfile::tempdir().expect("fixture directory");
    let origin = repository(root.path(), "origin");
    let fork = repository(root.path(), "fork");
    commit(&origin, "origin first");
    commit(&fork, "fork first");
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&origin)]);
    git_stdout(&local, &["remote", "add", "fork", &remote_url(&fork)]);
    git_stdout(&local, &["fetch", "--all"]);
    let origin_latest = commit(&origin, "origin second");
    let fork_before = git_stdout(&local, &["rev-parse", "fork/main"]);
    commit(&fork, "fork second");

    GixBackend
        .open(&local)
        .expect("open repository")
        .fetch_all_background_except(true, &["fork".to_string()], &CancellationToken::new())
        .expect("background fetch succeeds");

    assert_eq!(
        git_stdout(&local, &["rev-parse", "origin/main"]),
        origin_latest
    );
    assert_eq!(git_stdout(&local, &["rev-parse", "fork/main"]), fork_before);
}

#[test]
fn worktrees_share_a_fetch_signature_unless_their_own_config_changes_fetching() {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    commit(&remote, "first");
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&remote)]);
    git_stdout(&local, &["fetch", "origin"]);
    git_stdout(&local, &["reset", "--hard", "origin/main"]);
    let worktree = |name: &str| {
        let path = root.path().join(name);
        git_stdout(
            &local,
            &["worktree", "add", "-b", name, path.to_str().unwrap()],
        );
        path
    };
    let sparse = worktree("sparse");
    let narrowed = worktree("narrowed");
    git_stdout(&local, &["config", "extensions.worktreeConfig", "true"]);
    git_stdout(
        &sparse,
        &["config", "--worktree", "core.sparseCheckout", "true"],
    );
    git_stdout(
        &narrowed,
        &[
            "config",
            "--worktree",
            "remote.origin.fetch",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    );
    let signature = |path: &Path| {
        GixBackend
            .open(path)
            .expect("open worktree")
            .fetch_config_signature()
            .expect("signature")
    };
    assert_eq!(
        signature(&local),
        signature(&sparse),
        "worktree config unrelated to fetching keeps one fetch"
    );
    assert_ne!(
        signature(&local),
        signature(&narrowed),
        "a worktree that fetches different refspecs fetches on its own"
    );
}

#[test]
fn worktrees_whose_relative_remote_url_names_other_repositories_fetch_apart() {
    let root = tempfile::tempdir().expect("fixture directory");
    for side in ["a", "b"] {
        let remote = repository(&root.path().join(side), "remote");
        commit(&remote, side);
    }
    let local = repository(&root.path().join("a"), "checkout");
    commit(&local, "base");
    git_stdout(&local, &["remote", "add", "origin", "../remote"]);
    let worktree = |path: PathBuf| {
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        git_stdout(
            &local,
            &["worktree", "add", "-b", &name, path.to_str().unwrap()],
        );
        path
    };
    let beside = worktree(root.path().join("a").join("beside"));
    let elsewhere = worktree(root.path().join("b").join("elsewhere"));
    let signature = |path: &Path| {
        GixBackend
            .open(path)
            .expect("open worktree")
            .fetch_config_signature()
            .expect("signature")
    };
    assert_eq!(
        signature(&local),
        signature(&beside),
        "../remote is a/remote from both"
    );
    assert_ne!(
        signature(&local),
        signature(&elsewhere),
        "git fetches b/remote from b/elsewhere"
    );
}

#[test]
fn refs_fingerprint_moves_only_when_a_fetch_changes_tracking_refs_or_tags() {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    commit(&remote, "first");
    git_stdout(&remote, &["branch", "doomed"]);
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&remote)]);
    git_stdout(&local, &["fetch", "origin"]);
    let opened = GixBackend.open(&local).expect("open repository");
    let cancel = CancellationToken::new();
    let fingerprint = || opened.refs_fingerprint(&cancel).expect("fingerprint");
    let fetch = || {
        opened
            .fetch_all_background(true, &cancel)
            .expect("background fetch succeeds");
    };

    let settled = fingerprint();
    fetch();
    assert_eq!(fingerprint(), settled, "a no-op fetch moves nothing");

    commit(&remote, "second");
    fetch();
    let advanced = fingerprint();
    assert_ne!(advanced, settled, "a new remote commit");

    git_stdout(&remote, &["tag", "v1"]);
    fetch();
    let tagged = fingerprint();
    assert_ne!(tagged, advanced, "a new tag");

    git_stdout(&remote, &["branch", "-D", "doomed"]);
    fetch();
    assert_ne!(fingerprint(), tagged, "a pruned tracking branch");
}

#[test]
fn refs_fingerprint_moves_when_a_mirror_fetch_updates_its_branches() {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    commit(&remote, "first");
    let mirror = root.path().join("mirror.git");
    git_stdout(
        root.path(),
        &[
            "clone",
            "--mirror",
            &remote_url(&remote),
            mirror.to_str().unwrap(),
        ],
    );
    let opened = GixBackend.open(&mirror).expect("open mirror");
    let cancel = CancellationToken::new();
    let fingerprint = || opened.refs_fingerprint(&cancel).expect("fingerprint");
    let settled = fingerprint();
    let latest = commit(&remote, "second");
    opened
        .fetch_all_background(true, &cancel)
        .expect("background fetch succeeds");
    // A mirror's refspec writes refs/heads, not refs/remotes.
    assert_eq!(
        git_stdout(&mirror, &["rev-parse", "refs/heads/main"]),
        latest
    );
    assert_ne!(fingerprint(), settled, "the fetch moved main");
}

#[test]
fn background_fetch_updates_tracking_refs_without_changing_checkout() {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    let first = commit(&remote, "first");
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&remote)]);
    git_stdout(&local, &["fetch", "origin"]);
    git_stdout(&local, &["reset", "--hard", "origin/main"]);
    fs::write(local.join("file.txt"), "staged").expect("write staged contents");
    git_stdout(&local, &["add", "file.txt"]);
    fs::write(local.join("file.txt"), "working").expect("write unstaged contents");
    let index = git_stdout(&local, &["write-tree"]);
    let latest = commit(&remote, "second");

    let opened = GixBackend.open(&local).expect("open repository");
    let output = opened
        .fetch_all_background(true, &CancellationToken::new())
        .expect("background fetch succeeds");

    assert_eq!(output.exit_code, Some(0));
    assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), latest);
    assert_eq!(git_stdout(&local, &["rev-parse", "HEAD"]), first);
    assert_eq!(git_stdout(&local, &["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(local.join("file.txt")).unwrap(),
        "working"
    );
}

#[test]
fn background_fetch_skips_repository_credential_helpers_and_manual_fetch_works() {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    commit(&remote, "first");
    git_stdout(&remote, &["tag", "v1"]);
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&remote)]);
    git_stdout(&local, &["fetch", "origin"]);
    // An empty helper only drops the helpers set before it.
    git_stdout(&local, &["config", "credential.helper", ""]);
    let opened = GixBackend.open(&local).expect("open repository");
    let remote_tags = || {
        opened
            .list_remote_tags(&CancellationToken::new())
            .expect("tag lookup")
    };
    assert_eq!(remote_tags().len(), 1);
    let fetched = commit(&remote, "second");
    opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect("an empty helper starts no program");
    assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), fetched);
    let latest = commit(&remote, "third");
    let included = local.join("credential-config");
    fs::write(&included, "[credential]\nhelper = cache\n").expect("write inert config");
    git_stdout(
        &local,
        &[
            "config",
            "--local",
            "include.path",
            included.to_str().unwrap(),
        ],
    );

    let error = opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect_err("repository helper must pause unattended fetch");
    assert!(
        error
            .to_string()
            .contains("repository-configured credential helper")
    );
    assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), fetched);
    assert!(
        remote_tags().is_empty(),
        "the tag lookup is unattended too and contacts no remote"
    );

    opened.fetch_all(false).expect("manual fetch still works");
    assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), latest);
}

#[test]
fn background_fetch_leaves_staged_manual_credentials_available() {
    use gitcomet_core::auth::{
        GitAuthKind, ScopedStagedGitAuth, StagedGitAuth, take_staged_git_auth,
    };

    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    commit(&remote, "first");
    let local = repository(root.path(), "local");
    git_stdout(&local, &["remote", "add", "origin", &remote_url(&remote)]);
    let opened = GixBackend.open(&local).expect("open repository");
    let manual_auth = StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("fixture-user".into()),
        secret: "test-manual-fetch-secret".into(),
        challenge: None,
    };
    let _staged = ScopedStagedGitAuth::stage(manual_auth.clone());

    opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect("background fetch succeeds");

    assert_eq!(take_staged_git_auth(), Some(manual_auth));
}

#[cfg(unix)]
mod transport {
    use super::*;
    use gitcomet_core::test_support::http_remote::HttpRemote;

    mod cancellation;

    fn http_remote(repository: &Path) -> HttpRemote {
        HttpRemote::start(repository, "fixture-user", "test-stored-secret")
    }

    fn shell_path(path: &Path) -> String {
        shell_quote(&path.to_string_lossy())
    }

    fn shell_quote(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\\''"))
    }

    /// Sets `key` for `local` in the user's own configuration, as only such a
    /// setting may start a program in the background. Every test in the process
    /// reads that configuration, so call this only from an isolated one.
    fn set_trusted_config(local: &Path, file: &Path, key: &str, value: &str) {
        git_stdout(
            local,
            &["config", "--file", file.to_str().unwrap(), key, value],
        );
        let git_dir = local.join(".git").canonicalize().unwrap();
        let include = format!("includeIf.gitdir:{}.path", git_dir.display());
        git_stdout(
            local,
            &[
                "config",
                "--global",
                "--add",
                &include,
                file.to_str().unwrap(),
            ],
        );
    }

    fn install_remote(local: &Path, script: &Path, contents: &str) {
        fs::write(script, contents).expect("write remote transport");
        git_stdout(
            local,
            &[
                "remote",
                "add",
                "origin",
                "ssh://fixture.invalid/repository",
            ],
        );
        set_trusted_config(
            local,
            &script.with_extension("gitconfig"),
            "core.sshCommand",
            &format!("sh {}", shell_path(script)),
        );
        git_stdout(local, &["config", "ssh.variant", "ssh"]);
    }

    #[test]
    fn background_fetch_uses_stored_credentials_without_interactive_helpers() {
        if !crate::in_isolated_auth_test(
            module_path!(),
            "background_fetch_uses_stored_credentials_without_interactive_helpers",
        ) {
            return;
        }
        let root = tempfile::tempdir().expect("fixture directory");
        let remote = repository(root.path(), "remote");
        let latest = commit(&remote, "first");
        let local = repository(root.path(), "local");
        let server = http_remote(&remote);
        git_stdout(&local, &["remote", "add", "origin", &server.url()]);
        let popup = root.path().join("popup");
        let helper_called = root.path().join("helper-called");
        let stored = root.path().join("stored");
        let helper = format!(
            "!f() {{ if [ \"$GCM_INTERACTIVE\" != Never ] || [ \"$(git config --get credential.interactive)\" != false ]; then touch {}; exit 91; fi; touch {}; if [ -f {} ]; then printf 'username=fixture-user\\npassword=test-stored-secret\\n'; fi; }}; f",
            shell_path(&popup),
            shell_path(&helper_called),
            shell_path(&stored),
        );
        set_trusted_config(
            &local,
            &root.path().join("trusted.gitconfig"),
            "credential.helper",
            &helper,
        );
        git_stdout(&local, &["config", "credential.interactive", "true"]);
        let opened = GixBackend.open(&local).expect("open repository");

        let missing = opened.fetch_all_background(false, &CancellationToken::new());

        assert!(
            missing.is_err(),
            "missing credentials must refuse the fetch"
        );
        assert!(
            !popup.exists(),
            "the helper must not open an interactive flow"
        );
        assert!(
            helper_called.exists(),
            "stored credentials were queried: {missing:?}"
        );
        assert_eq!(server.authorized_requests(), [] as [String; 0]);

        fs::write(&stored, "available").expect("install stored credential fixture");
        opened
            .fetch_all_background(false, &CancellationToken::new())
            .expect("stored credentials permit the background fetch");

        assert!(!server.authorized_requests().is_empty());
        assert!(!popup.exists());
        assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), latest);
    }

    #[test]
    fn remote_tag_lookup_never_opens_an_interactive_credential_flow() {
        if !crate::in_isolated_auth_test(
            module_path!(),
            "remote_tag_lookup_never_opens_an_interactive_credential_flow",
        ) {
            return;
        }
        let root = tempfile::tempdir().expect("fixture directory");
        let remote = repository(root.path(), "remote");
        commit(&remote, "first");
        let local = repository(root.path(), "local");
        let server = http_remote(&remote);
        git_stdout(&local, &["remote", "add", "origin", &server.url()]);
        let popup = root.path().join("popup");
        let helper_called = root.path().join("helper-called");
        let helper = format!(
            "!f() {{ touch {}; if [ \"$GCM_INTERACTIVE\" != Never ] || [ \"$(git config --get credential.interactive)\" != false ]; then touch {}; fi; }}; f",
            shell_path(&helper_called),
            shell_path(&popup),
        );
        git_stdout(&local, &["config", "credential.interactive", "true"]);
        // The repository's own helper is not started at all.
        git_stdout(&local, &["config", "credential.helper", &helper]);
        let opened = GixBackend.open(&local).expect("open repository");
        assert!(
            opened
                .list_remote_tags(&CancellationToken::new())
                .expect("tag lookup")
                .is_empty()
        );
        assert!(!helper_called.exists(), "the repository chose this program");

        git_stdout(&local, &["config", "--unset", "credential.helper"]);
        set_trusted_config(
            &local,
            &root.path().join("trusted.gitconfig"),
            "credential.helper",
            &helper,
        );
        // Remote tags are best-effort: a refused remote leaves no tags.
        let tags = opened
            .list_remote_tags(&CancellationToken::new())
            .expect("tag lookup");

        assert!(tags.is_empty());
        assert!(helper_called.exists(), "stored credentials were queried");
        assert!(
            !popup.exists(),
            "the tag lookup must not open an interactive flow"
        );
        assert_eq!(server.authorized_requests(), [] as [String; 0]);
    }

    #[test]
    fn background_fetch_reuses_only_verified_cached_ssh_passphrases() {
        if !crate::in_isolated_auth_test(
            module_path!(),
            "background_fetch_reuses_only_verified_cached_ssh_passphrases",
        ) {
            return;
        }
        use gitcomet_core::auth::{
            AuthChallenge, GitAuthKind, PassphraseValidation, StagedGitAuth,
            clear_session_passphrase, remember_verified_passphrase, validate_passphrase,
        };

        clear_session_passphrase();
        let root = tempfile::tempdir().expect("fixture directory");
        let remote = repository(root.path(), "remote");
        let latest = commit(&remote, "first");
        let local = repository(root.path(), "local");
        let key = root.path().join("identity");
        let keygen = std::process::Command::new("ssh-keygen")
            .args([
                "-t",
                "ed25519",
                "-q",
                "-N",
                "test-cached-key-passphrase",
                "-f",
            ])
            .arg(&key)
            .output()
            .expect("generate fixture SSH key");
        assert!(keygen.status.success(), "fixture SSH key generation failed");
        let prompt = format!("Enter passphrase for key '{}':", key.display());
        let transferred = root.path().join("transferred");
        install_remote(
            &local,
            &root.path().join("transport.sh"),
            &format!(
                "set -eu\npassphrase=$(\"$SSH_ASKPASS\" {})\n[ \"$passphrase\" = test-cached-key-passphrase ]\ntouch {}\nexec git-upload-pack {}\n",
                shell_quote(&prompt),
                shell_path(&transferred),
                shell_path(&remote),
            ),
        );
        let opened = GixBackend.open(&local).expect("open repository");

        assert!(
            opened
                .fetch_all_background(false, &CancellationToken::new())
                .is_err()
        );
        assert!(!transferred.exists());

        let challenge = AuthChallenge::from_prompt(GitAuthKind::Passphrase, prompt);
        let auth = StagedGitAuth {
            kind: GitAuthKind::Passphrase,
            username: None,
            secret: "test-cached-key-passphrase".into(),
            challenge: Some(challenge.clone()),
        };
        assert_eq!(
            validate_passphrase(&challenge, &auth, &CancellationToken::new()),
            PassphraseValidation::Verified,
        );
        assert!(remember_verified_passphrase(&challenge, &auth));

        opened
            .fetch_all_background(false, &CancellationToken::new())
            .expect("verified cached passphrase permits the background fetch");

        assert!(transferred.exists());
        assert_eq!(git_stdout(&local, &["rev-parse", "origin/main"]), latest);
        clear_session_passphrase();
    }
}
