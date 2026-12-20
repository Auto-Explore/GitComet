//! The proxy policy reaches every Git command GitComet starts, including
//! background fetch, and Direct overrides a proxy in the user's Git config.

use crate::git_cli::git_stdout;
use gitcomet_core::git_network::{ProxyPolicy, RemoteConnectionTest, set_repository_proxy};
use gitcomet_core::services::{CancellationToken, GitBackend};
use gitcomet_git_gix::GixBackend;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

const REMOTE: &str = "http://gitcomet-proxy-test.invalid/repo.git";

/// A proxy that records each request line and answers 502.
struct FakeProxy {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeProxy {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake proxy");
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
                let _ = stream.write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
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
    let proxy = FakeProxy::start();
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
    let proxy = FakeProxy::start();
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

#[test]
fn the_connection_test_reports_an_unreachable_proxy_and_a_missing_http_remote() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("unreachable");
    repository(&repo);
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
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
