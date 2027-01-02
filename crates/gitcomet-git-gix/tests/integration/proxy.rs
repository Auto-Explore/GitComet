//! The proxy policy reaches every Git command GitComet starts, including
//! background fetch, and Direct overrides a proxy in the user's Git config.

use crate::git_cli::git_stdout;
use gitcomet_core::auth::provided::GitCredentialAnswer;
use gitcomet_core::git_network::{ProxyPolicy, RemoteConnectionTest, set_repository_proxy};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_core::test_support::git_credentials;
use gitcomet_git_gix::GixBackend;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

const REMOTE: &str = "http://gitcomet-proxy-test.invalid/repo.git";

/// A server that records each request line and gives every one the same answer.
struct FakeServer {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    /// A proxy that can never reach the remote.
    fn proxy() -> Self {
        Self::answering("502 Bad Gateway", "")
    }

    fn answering(status: &str, body: &str) -> Self {
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake server");
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buffer = [0_u8; 2048];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]);
                let line = request.lines().next().unwrap_or_default().to_owned();
                seen.lock().unwrap().push(line);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn repository(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    git_stdout(path, &["init", "-b", "main"]);
    git_stdout(path, &["remote", "add", "origin", REMOTE]);
}

fn background_fetch(path: &Path) {
    let result = GixBackend
        .open(path)
        .expect("open repository")
        .fetch_all_background_except(false, &[], &CancellationToken::new());
    assert!(result.is_err(), "nothing answers for the remote");
}

#[test]
fn background_fetch_goes_through_a_custom_proxy() {
    let proxy = FakeServer::proxy();
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("custom");
    repository(&repo);
    let policy = ProxyPolicy::custom(&proxy.url, "").unwrap();
    set_repository_proxy(&repo, Some(policy.clone()));

    background_fetch(&repo);
    let requests = proxy.requests();
    assert!(
        requests
            .iter()
            .any(|line| line.contains("gitcomet-proxy-test.invalid")),
        "{requests:?}"
    );

    let opened = GixBackend.open(&repo).unwrap();
    let test = opened
        .test_remote_connection(&policy, &CancellationToken::new())
        .unwrap();
    assert!(
        matches!(&test, RemoteConnectionTest::RemoteFailed { remote, .. } if remote == "origin"),
        "{test:?}"
    );
    set_repository_proxy(&repo, None);
}

#[test]
fn direct_overrides_a_proxy_in_the_git_configuration() {
    let proxy = FakeServer::proxy();
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("direct");
    repository(&repo);
    // As if the user's own configuration named a proxy.
    git_stdout(&repo, &["config", "http.proxy", &proxy.url]);

    background_fetch(&repo);
    assert_eq!(
        proxy.requests().len(),
        1,
        "without a rule Git's own setting applies"
    );

    set_repository_proxy(&repo, Some(ProxyPolicy::Direct));
    background_fetch(&repo);
    assert_eq!(
        proxy.requests().len(),
        1,
        "Direct connects without the proxy"
    );
    set_repository_proxy(&repo, None);
}

/// The address of a proxy that nobody runs any more.
fn offline_proxy() -> String {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", closed.local_addr().unwrap())
}

#[test]
fn the_connection_test_needs_no_proxy_for_a_remote_git_reaches_without_it() {
    // What a server without Git's smart protocol answers for `info/refs`.
    let refs = "7d8460f84630936355c74b54649b447c2fefbbd7\trefs/heads/main\n";
    let remote = FakeServer::answering("200 OK", refs);
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("bypass");
    repository(&repo);
    let url = format!("{}/repo.git", remote.url);
    git_stdout(&repo, &["remote", "set-url", "origin", &url]);
    let opened = GixBackend.open(&repo).unwrap();
    let reaches = |proxy: &str, bypass: &str, message: &str| {
        let policy = ProxyPolicy::custom(proxy, bypass).unwrap();
        let test = opened
            .test_remote_connection(&policy, &CancellationToken::new())
            .unwrap();
        assert!(test.message().starts_with(message), "{test:?}");
    };

    let offline = offline_proxy();
    let running = FakeServer::proxy();
    for proxy in [&offline, &running.url] {
        reaches(
            proxy,
            "127.0.0.1",
            "Reached origin, which is on the bypass list (",
        );
    }
    assert!(running.requests().is_empty(), "{:?}", running.requests());
    // The remote answers a proxy request as well as its own.
    reaches(&remote.url, "", "Reached origin through the proxy (");

    // Git prefers a proxy of its own configuration, here none at all.
    git_stdout(&repo, &["config", "remote.origin.proxy", ""]);
    reaches(&offline, "", "Reached origin (");
}

#[test]
fn the_connection_test_reports_an_unreachable_proxy_and_a_missing_http_remote() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("unreachable");
    repository(&repo);
    let url = offline_proxy();
    let opened = GixBackend.open(&repo).unwrap();
    let policy = ProxyPolicy::custom(&url, "").unwrap();
    let test = opened
        .test_remote_connection(&policy, &CancellationToken::new())
        .unwrap();
    assert!(
        matches!(test, RemoteConnectionTest::ProxyUnreachable(_)),
        "{test:?}"
    );
    assert!(
        test.message()
            .starts_with("Cannot connect to the proxy at 127.0.0.1:")
    );

    git_stdout(
        &repo,
        &["remote", "set-url", "origin", "git@example.invalid:r.git"],
    );
    let test = opened
        .test_remote_connection(&ProxyPolicy::Direct, &CancellationToken::new())
        .unwrap();
    assert_eq!(test, RemoteConnectionTest::NoHttpRemote);

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(
        opened
            .test_remote_connection(&ProxyPolicy::Direct, &cancelled)
            .is_err()
    );
}

#[test]
fn a_failed_connection_test_names_gits_cause_and_not_an_extensions_missing_login() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("signed-out");
    repository(&repo);
    let url = format!("{}/repo.git", offline_proxy());
    git_stdout(&repo, &["remote", "set-url", "origin", &url]);
    let _installed = git_credentials::install(Some(Arc::new(|_| {
        GitCredentialAnswer::default()
            .with_unavailable(vec!["The test connection has expired.".to_owned()])
    })));

    let test = GixBackend
        .open(&repo)
        .unwrap()
        .test_remote_connection(&ProxyPolicy::Direct, &CancellationToken::new())
        .unwrap();

    assert!(
        matches!(&test, RemoteConnectionTest::RemoteFailed { detail, .. } if detail.contains(&url)),
        "{test:?}"
    );
}
