use crate::git_cli::{git_stdout, run_git};
use gitcomet_core::auth::provided::{
    GitCredentialAnswer, GitCredentialTarget, ProvidedGitCredential,
};
use gitcomet_core::auth::{
    AuthChallenge, AuthOutcome, GitAuthKind, StagedGitAuth, clear_staged_git_auth,
    stage_git_auth_for_current_thread,
};
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::ErrorKind;
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{CancellationToken, GitBackend, PullFetchScope, PullMode};
use gitcomet_core::tag_push::{TagPushMode, TagPushRequest};
use gitcomet_core::test_support::git_credentials::{self, InstalledGitCredentialProvider};
use gitcomet_core::test_support::git_lfs::{LFS_FILTER, git_lfs_available};
use gitcomet_core::test_support::http_remote::HttpRemote;
use gitcomet_git_gix::{GixBackend, register_test_git_config_for_root, repository_uses_lfs};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const USERNAME: &str = "x-access-token";
const TOKEN: &str = "accepted-test-token";

fn repository(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(&path).expect("create fixture repository");
    run_git(&path, &["init", "-q", "-b", "main"]);
    crate::git_cli::configure_test_commits(&path);
    path
}

fn commit(repo: &Path, file: &str, contents: &str) -> String {
    fs::write(repo.join(file), contents).expect("write fixture file");
    run_git(repo, &["add", file]);
    run_git(repo, &["commit", "-qm", contents.trim()]);
    git_stdout(repo, &["rev-parse", "HEAD"])
}

struct Provided {
    asked: Arc<Mutex<Vec<PathBuf>>>,
    _installed: InstalledGitCredentialProvider,
}

impl Provided {
    fn nothing() -> Self {
        clear_staged_git_auth();
        Self {
            asked: Arc::default(),
            _installed: git_credentials::install(None),
        }
    }

    fn signing_in(url: &str, token: &str) -> Self {
        clear_staged_git_auth();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        let credential = ProvidedGitCredential::new(
            url,
            USERNAME,
            token,
            "Git signed in as alice through a test connection.",
        )
        .expect("a valid credential");
        let installed = git_credentials::install(Some(Arc::new(move |request| {
            if let GitCredentialTarget::Repository(workdir) = request.target {
                seen.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(workdir.to_path_buf());
            }
            GitCredentialAnswer::new(vec![credential.clone()])
        })));
        Self {
            asked,
            _installed: installed,
        }
    }

    fn asked_about(&self) -> Vec<PathBuf> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Provided {
    fn drop(&mut self) {
        clear_staged_git_auth();
    }
}

struct Served {
    _root: tempfile::TempDir,
    server: HttpRemote,
    remote: PathBuf,
    local: PathBuf,
    latest: String,
    own_helper_calls: PathBuf,
}

fn served_repository() -> Served {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    let latest = commit(&remote, "file.txt", "first\n");
    let server = HttpRemote::start(&remote, USERNAME, TOKEN);
    let local = repository(root.path(), "local");
    run_git(&local, &["remote", "add", "origin", &server.url()]);
    let own_helper_calls = root.path().join("own-helper-calls");
    let users_config = root.path().join("user.gitconfig");
    run_git(
        &local,
        &[
            "config",
            "--file",
            users_config.to_str().expect("a UTF-8 path"),
            "credential.helper",
            &format!(
                "!f() {{ echo \"$1\" >> '{}'; }}; f",
                own_helper_calls.display()
            ),
        ],
    );
    // Not the repository's: automatic fetch skips one that sets a helper.
    register_test_git_config_for_root(
        canonicalize_or_original(root.path().to_path_buf()),
        users_config,
    );
    Served {
        _root: root,
        server,
        remote,
        local,
        latest,
        own_helper_calls,
    }
}

fn login_challenge(server: &HttpRemote) -> AuthChallenge {
    AuthChallenge::for_refused_credential(&server.url())
}

fn auth_outcome(error: &gitcomet_core::error::Error) -> Option<AuthOutcome> {
    match error.kind() {
        ErrorKind::Git(failure) => failure.auth_outcome().cloned(),
        _ => None,
    }
}

#[test]
fn a_fetch_signs_in_with_the_provided_credential_and_asks_nobody_else() {
    let served = served_repository();
    let provided = Provided::signing_in(&served.server.url(), TOKEN);
    let opened = GixBackend.open(&served.local).expect("open repository");

    opened
        .fetch_all(false)
        .expect("the provided credential permits the fetch");

    assert_eq!(
        git_stdout(&served.local, &["rev-parse", "origin/main"]),
        served.latest
    );
    assert!(!served.server.authorized_requests().is_empty());
    assert!(
        !served.own_helper_calls.exists(),
        "the user's own helper was neither asked nor told to store the token"
    );
    assert!(
        provided
            .asked_about()
            .contains(&canonicalize_or_original(served.local)),
        "the provider is asked about the repository the command runs in"
    );
}

#[test]
fn a_background_fetch_signs_in_with_the_provided_credential_too() {
    let served = served_repository();
    let _provided = Provided::signing_in(&served.server.url(), TOKEN);
    let opened = GixBackend.open(&served.local).expect("open repository");

    opened
        .fetch_all_background(false, &CancellationToken::new())
        .expect("the provided credential permits the background fetch");

    assert_eq!(
        git_stdout(&served.local, &["rev-parse", "origin/main"]),
        served.latest
    );
    assert!(!served.own_helper_calls.exists());
}

#[test]
fn a_tag_push_preview_signs_in_with_the_provided_credential_and_asks_no_other_helper() {
    let served = served_repository();
    let head = commit(&served.local, "file.txt", "local\n");
    let request = TagPushRequest {
        mode: TagPushMode::All,
        remote: "origin".into(),
        expected_destinations: None,
        branch: "main".into(),
        local_branch: "main".into(),
        head: CommitId(head.into()),
        set_upstream: false,
    };
    let opened = GixBackend.open(&served.local).expect("open repository");
    let preview = || {
        opened
            .preview_tag_push(&request, &CancellationToken::new())
            .expect_err("the fixture server takes no push")
    };

    {
        let _provided = Provided::nothing();
        preview();
        assert_eq!(served.server.authorized_requests(), [] as [String; 0]);
    }
    let _provided = Provided::signing_in(&served.server.url(), TOKEN);
    preview();

    assert_eq!(
        served
            .server
            .authorized_requests()
            .first()
            .map(String::as_str),
        Some("GET info/refs")
    );
    assert!(!served.own_helper_calls.exists());
}

#[test]
fn without_a_provider_the_same_fetch_is_refused() {
    let served = served_repository();
    let _provided = Provided::nothing();
    let opened = GixBackend.open(&served.local).expect("open repository");

    let refused = opened.fetch_all(false);

    assert!(refused.is_err(), "nothing signs this fetch in");
    assert_eq!(served.server.authorized_requests(), [] as [String; 0]);
}

#[test]
fn a_credential_the_server_rejects_asks_for_a_login_and_a_typed_one_then_gets_through() {
    let served = served_repository();
    let _provided = Provided::signing_in(&served.server.url(), "revoked-test-token");
    let opened = GixBackend.open(&served.local).expect("open repository");

    let rejected = opened
        .fetch_all(false)
        .expect_err("the server refuses the revoked token");

    let challenge = login_challenge(&served.server);
    assert_eq!(
        auth_outcome(&rejected),
        Some(AuthOutcome::Rejected(challenge.clone())),
        "{rejected:?}"
    );
    assert_eq!(served.server.authorized_requests(), [] as [String; 0]);

    stage_git_auth_for_current_thread(StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some(USERNAME.into()),
        secret: TOKEN.into(),
        challenge: Some(challenge),
    });
    opened
        .fetch_all(false)
        .expect("the typed login replaces the rejected credential");

    assert_eq!(
        git_stdout(&served.local, &["rev-parse", "origin/main"]),
        served.latest
    );
}

fn use_lfs(repo: &Path) {
    for (key, value) in LFS_FILTER {
        run_git(repo, &["config", key, value]);
    }
}

fn smudge_only(repo: &Path) {
    for key in ["filter.lfs.process", "filter.lfs.clean"] {
        run_git(repo, &["config", "--unset", key]);
    }
    run_git(repo, &["config", "filter.lfs.required", "false"]);
}

struct LargeFiles {
    _root: tempfile::TempDir,
    server: HttpRemote,
    local: PathBuf,
}

fn served_large_files() -> LargeFiles {
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    use_lfs(&remote);
    commit(&remote, ".gitattributes", "*.bin filter=lfs -text\n");
    commit(&remote, "a.bin", "the first large file\n");
    run_git(&remote, &["switch", "-qc", "other"]);
    commit(&remote, "b.bin", "the second large file\n");
    run_git(&remote, &["switch", "-q", "main"]);
    let server = HttpRemote::start(&remote, USERNAME, TOKEN);

    let local = repository(root.path(), "local");
    use_lfs(&local);
    run_git(&local, &["remote", "add", "origin", &server.url()]);
    let signed_in =
        format!("credential.helper=!f() {{ echo username={USERNAME}; echo password={TOKEN}; }}; f");
    run_git(&local, &["-c", &signed_in, "fetch", "-q", "origin"]);
    run_git(
        &local,
        &["-c", &signed_in, "switch", "-qc", "main", "origin/main"],
    );
    run_git(&local, &["branch", "-q", "other", "origin/other"]);
    LargeFiles {
        _root: root,
        server,
        local,
    }
}

fn lfs_batches(server: &HttpRemote) -> usize {
    server
        .authorized_requests()
        .iter()
        .filter(|request| request.as_str() == "POST info/lfs/objects/batch")
        .count()
}

#[test]
fn a_checkout_in_a_repository_that_uses_lfs_downloads_through_the_provided_credential() {
    if !git_lfs_available() {
        return;
    }
    let large = served_large_files();
    assert_eq!(
        fs::read_to_string(large.local.join("a.bin")).expect("the first large file"),
        "the first large file\n"
    );
    assert!(repository_uses_lfs(&large.local));
    let batches_before = lfs_batches(&large.server);
    let _provided = Provided::signing_in(&large.server.url(), TOKEN);
    let opened = GixBackend.open(&large.local).expect("open repository");

    opened
        .checkout_branch("other")
        .expect("the checkout downloads the second large file");

    assert_eq!(
        fs::read_to_string(large.local.join("b.bin")).expect("the second large file"),
        "the second large file\n"
    );
    assert_eq!(lfs_batches(&large.server), batches_before + 1);
}

#[test]
fn a_checkout_downloads_through_the_provided_credential_where_only_the_smudge_filter_is_set() {
    if !git_lfs_available() {
        return;
    }
    let large = served_large_files();
    smudge_only(&large.local);
    let batches_before = lfs_batches(&large.server);
    let _provided = Provided::signing_in(&large.server.url(), TOKEN);
    let opened = GixBackend.open(&large.local).expect("open repository");

    opened
        .checkout_branch("other")
        .expect("the checkout downloads the second large file");

    assert_eq!(
        fs::read_to_string(large.local.join("b.bin")).expect("the second large file"),
        "the second large file\n"
    );
    assert_eq!(lfs_batches(&large.server), batches_before + 1);
}

#[test]
fn a_checkout_whose_credential_the_server_rejects_says_whose_it_was_and_asks_for_no_login() {
    if !git_lfs_available() {
        return;
    }
    let large = served_large_files();
    let _provided = Provided::signing_in(&large.server.url(), "revoked-test-token");
    let opened = GixBackend.open(&large.local).expect("open repository");

    let rejected = opened
        .checkout_branch("other")
        .expect_err("the server refuses the revoked token");

    let ErrorKind::Git(failure) = rejected.kind() else {
        panic!("a Git failure: {rejected:?}");
    };
    assert!(
        !matches!(
            failure.auth_outcome(),
            Some(AuthOutcome::Rejected(_) | AuthOutcome::NeedsInput(_))
        ),
        "{failure:?}"
    );
    let said = String::from_utf8_lossy(failure.stderr());
    assert!(
        said.contains("Git signed in as alice through a test connection."),
        "{said}"
    );
}

#[test]
fn a_pull_that_stops_on_conflicts_says_nothing_of_the_credential_its_fetch_used() {
    let served = served_repository();
    let _provided = Provided::signing_in(&served.server.url(), TOKEN);
    let opened = GixBackend.open(&served.local).expect("open repository");
    opened
        .fetch_all(false)
        .expect("the provided credential permits the fetch");
    run_git(&served.local, &["reset", "-q", "--hard", "origin/main"]);
    run_git(
        &served.local,
        &["branch", "-q", "--set-upstream-to=origin/main"],
    );
    commit(&served.remote, "file.txt", "theirs\n");
    run_git(&served.remote, &["update-server-info"]);
    commit(&served.local, "file.txt", "ours\n");
    let fetched_before = served.server.authorized_requests().len();

    let stopped = opened
        .pull(PullMode::Merge, PullFetchScope::UpstreamBranch)
        .expect_err("the merge stops on the conflict");

    assert!(
        served.server.authorized_requests().len() > fetched_before,
        "the pull fetched with the provided credential"
    );
    let ErrorKind::Git(failure) = stopped.kind() else {
        panic!("a Git failure: {stopped:?}");
    };
    assert!(
        String::from_utf8_lossy(failure.stdout()).contains("Automatic merge failed"),
        "{failure:?}"
    );
    let said = String::from_utf8_lossy(failure.stderr());
    assert!(!said.contains("Git signed in as"), "{said}");
}

#[test]
fn a_checkout_leaves_a_typed_login_for_the_command_it_was_typed_for() {
    if !git_lfs_available() {
        return;
    }
    let large = served_large_files();
    let _provided = Provided::signing_in(&large.server.url(), TOKEN);
    let typed = StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "typed-test-secret".into(),
        challenge: Some(AuthChallenge::from_prompt(
            GitAuthKind::UsernamePassword,
            "Username for 'https://other.test': ",
        )),
    };
    stage_git_auth_for_current_thread(typed.clone());
    let opened = GixBackend.open(&large.local).expect("open repository");

    opened
        .checkout_branch("other")
        .expect("the checkout downloads the second large file");

    assert_eq!(gitcomet_core::auth::take_staged_git_auth(), Some(typed));
}

#[test]
fn without_a_provider_the_same_checkout_cannot_download() {
    if !git_lfs_available() {
        return;
    }
    let large = served_large_files();
    let batches_before = lfs_batches(&large.server);
    let _provided = Provided::nothing();
    let opened = GixBackend.open(&large.local).expect("open repository");

    let refused = opened.checkout_branch("other");

    assert!(refused.is_err(), "nothing signs the download in");
    assert_eq!(lfs_batches(&large.server), batches_before);
}

#[test]
fn a_repository_uses_lfs_once_its_filter_is_configured() {
    if !git_lfs_available() {
        return;
    }
    let root = tempfile::tempdir().expect("fixture directory");
    let turned_off = repository(root.path(), "turned-off");
    use_lfs(&turned_off);
    run_git(&turned_off, &["config", "filter.lfs.process", ""]);
    commit(&turned_off, "file.txt", "first\n");
    assert!(
        !repository_uses_lfs(&turned_off),
        "an emptied process turns the filter off, whatever else is set here or for the machine"
    );

    let configured = repository(root.path(), "configured");
    use_lfs(&configured);
    commit(&configured, "file.txt", "first\n");
    assert!(
        repository_uses_lfs(&configured),
        "its first large file is still to be downloaded"
    );

    let smudging = repository(root.path(), "smudging");
    use_lfs(&smudging);
    smudge_only(&smudging);
    commit(&smudging, "file.txt", "first\n");
    assert!(
        repository_uses_lfs(&smudging),
        "without a process, the smudge command downloads"
    );
    assert!(!repository_uses_lfs(&root.path().join("missing")));
}

#[test]
fn the_first_large_file_of_a_clone_downloads_through_the_provided_credential() {
    if !git_lfs_available() {
        return;
    }
    let root = tempfile::tempdir().expect("fixture directory");
    let remote = repository(root.path(), "remote");
    use_lfs(&remote);
    commit(&remote, "file.txt", "no large file yet\n");
    run_git(&remote, &["switch", "-qc", "other"]);
    commit(&remote, ".gitattributes", "*.bin filter=lfs -text\n");
    commit(&remote, "b.bin", "the first large file\n");
    run_git(&remote, &["switch", "-q", "main"]);
    let server = HttpRemote::start(&remote, USERNAME, TOKEN);
    let local = repository(root.path(), "local");
    use_lfs(&local);
    run_git(&local, &["remote", "add", "origin", &server.url()]);
    let signed_in =
        format!("credential.helper=!f() {{ echo username={USERNAME}; echo password={TOKEN}; }}; f");
    run_git(&local, &["-c", &signed_in, "fetch", "-q", "origin"]);
    run_git(
        &local,
        &["-c", &signed_in, "switch", "-qc", "main", "origin/main"],
    );
    run_git(&local, &["branch", "-q", "other", "origin/other"]);
    assert!(
        !local.join(".git/lfs/objects").exists(),
        "nothing large was downloaded yet"
    );
    let _provided = Provided::signing_in(&server.url(), TOKEN);
    let opened = GixBackend.open(&local).expect("open repository");

    opened
        .checkout_branch("other")
        .expect("the checkout downloads the large file");

    assert_eq!(
        fs::read_to_string(local.join("b.bin")).expect("the large file"),
        "the first large file\n"
    );
    assert_eq!(lfs_batches(&server), 1);
}

#[test]
fn listing_worktrees_in_a_repository_that_uses_lfs_asks_for_no_credential() {
    let root = tempfile::tempdir().expect("fixture directory");
    let repo = repository(root.path(), "repo");
    use_lfs(&repo);
    commit(&repo, "file.txt", "first\n");
    let linked = root.path().join("linked");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--",
            linked.to_str().expect("a path"),
        ],
    );
    let provided = Provided::signing_in("https://forge.test/team/api.git", TOKEN);
    let opened = GixBackend.open(&repo).expect("open repository");

    let listed = opened
        .list_worktrees(&gitcomet_core::services::CancellationToken::default())
        .expect("the worktrees");

    assert_eq!(listed.len(), 2);
    let asked_here: Vec<PathBuf> = provided
        .asked_about()
        .into_iter()
        .filter(|workdir| workdir.starts_with(root.path()))
        .collect();
    assert_eq!(asked_here, Vec::<PathBuf>::new());
}
