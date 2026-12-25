use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use futures::AsyncReadExt as _;
use futures::executor::block_on;
use gitcomet_http::Client;
use gpui::http_client::{AsyncBody, HttpClient as _, Response};

/// The response ceiling the client promises.
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Set in the child process a local-server test re-runs in.
const DIRECT_CHILD_MARKER: &str = "GITCOMET_HTTP_TEST_DIRECT_CHILD";

/// In the parent, runs test `name` again in a child process that reaches
/// 127.0.0.1 directly, and returns false; in that child, returns true.
///
/// The client takes proxies from the environment, and on macOS and Windows from
/// system settings, which would send loopback requests through a proxy.
/// `NO_PROXY` wins over both, and `unsafe_code = forbid` rules out setting it
/// in this process.
fn in_direct_child(name: &str) -> bool {
    if std::env::var_os(DIRECT_CHILD_MARKER).is_some() {
        return true;
    }
    let output = Command::new(std::env::current_exe().expect("current test executable"))
        .env(DIRECT_CHILD_MARKER, "1")
        .env("NO_PROXY", "127.0.0.1")
        .args(["--exact", name, "--nocapture"])
        .output()
        .expect("run child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    eprint!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success(),
        "{name} failed in its child process"
    );
    assert!(
        stdout.contains(" 1 passed;"),
        "{name} did not run in its child process"
    );
    false
}

/// A local server answering each connection's request path through `respond`.
struct TestServer {
    base: String,
    requests: Arc<AtomicUsize>,
}

impl TestServer {
    fn start(respond: impl Fn(&str, &mut TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let path = read_request_path(&stream);
                counter.fetch_add(1, Ordering::SeqCst);
                respond(&path, &mut stream);
            }
        });
        Self { base, requests }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

fn read_request_path(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).expect("request line");
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).expect("request header");
        if header == "\r\n" || header.is_empty() {
            break;
        }
    }
    request_line
        .split_whitespace()
        .nth(1)
        .expect("request path")
        .to_owned()
}

fn reply(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    let mut response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("Connection: close\r\n\r\n");
    response.push_str(body);
    stream
        .write_all(response.as_bytes())
        .expect("write response");
}

fn client() -> Client {
    Client::new("gitcomet-http-tests")
}

fn get(url: &str, follow_redirects: bool) -> anyhow::Result<Response<AsyncBody>> {
    block_on(client().get(url, AsyncBody::empty(), follow_redirects))
}

fn body(response: Response<AsyncBody>) -> Vec<u8> {
    let mut body = Vec::new();
    block_on(response.into_body().read_to_end(&mut body)).expect("read the body");
    body
}

#[test]
fn get_follows_relative_and_absolute_redirects() {
    if !in_direct_child("get_follows_relative_and_absolute_redirects") {
        return;
    }
    let server = TestServer::start(|path, stream| match path {
        "/start" => reply(stream, "302 Found", &[("Location", "/middle")], ""),
        "/middle" => {
            let addr = stream.local_addr().expect("server address");
            let target = format!("http://{addr}/end");
            reply(
                stream,
                "301 Moved Permanently",
                &[("Location", &target)],
                "",
            );
        }
        "/end" => reply(stream, "200 OK", &[], "arrived"),
        _ => reply(stream, "404 Not Found", &[], ""),
    });

    let response = get(&server.url("/start"), true).expect("redirects resolve");

    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(body(response), b"arrived");
    assert_eq!(server.request_count(), 3);
}

#[test]
fn get_returns_the_redirect_itself_when_not_following() {
    if !in_direct_child("get_returns_the_redirect_itself_when_not_following") {
        return;
    }
    let server = TestServer::start(|path, stream| match path {
        "/start" => reply(stream, "302 Found", &[("Location", "/end")], "moved"),
        _ => reply(stream, "200 OK", &[], "should not be fetched"),
    });

    let response = get(&server.url("/start"), false).expect("a response");

    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(body(response), b"moved");
    assert_eq!(
        server.request_count(),
        1,
        "the redirect must not be followed"
    );
}

#[test]
fn get_fails_past_the_redirect_limit() {
    if !in_direct_child("get_fails_past_the_redirect_limit") {
        return;
    }
    let server = TestServer::start(|_, stream| {
        reply(stream, "302 Found", &[("Location", "/again")], "");
    });

    let Err(error) = get(&server.url("/again"), true) else {
        panic!("an endless redirect chain must fail");
    };

    assert!(error.to_string().contains("redirects"), "{error}");
    assert_eq!(
        server.request_count(),
        6,
        "the first request and five redirects"
    );
}

#[test]
fn get_returns_a_redirect_without_location_as_is() {
    if !in_direct_child("get_returns_a_redirect_without_location_as_is") {
        return;
    }
    let server = TestServer::start(|_, stream| reply(stream, "302 Found", &[], "nowhere"));

    let response = get(&server.url("/start"), true).expect("a response");

    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(body(response), b"nowhere");
}

#[test]
fn get_refuses_a_redirect_to_a_non_http_url() {
    if !in_direct_child("get_refuses_a_redirect_to_a_non_http_url") {
        return;
    }
    let server = TestServer::start(|_, stream| {
        reply(
            stream,
            "302 Found",
            &[("Location", "file:///etc/passwd")],
            "",
        );
    });

    let Err(error) = get(&server.url("/start"), true) else {
        panic!("a redirect off HTTP must fail");
    };

    assert!(error.to_string().contains("non-HTTP"), "{error}");
}

#[test]
fn get_fails_on_a_body_over_the_ceiling() {
    if !in_direct_child("get_fails_on_a_body_over_the_ceiling") {
        return;
    }
    let server = TestServer::start(|_, stream| {
        let body = vec![b'x'; MAX_RESPONSE_BYTES + 1];
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        // The client hangs up once it sees the excess, so the write may fail.
        let _ = stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(&body));
    });

    let Err(error) = get(&server.url("/large"), true) else {
        panic!("a body past the ceiling must fail instead of filling memory");
    };

    assert!(error.to_string().contains("limit"), "{error}");
}

#[test]
fn a_malformed_url_fails_instead_of_panicking() {
    // Image sources come from repository content, so the client is handed
    // whatever a document happens to contain.
    let result = get("not a url", true);

    assert!(result.is_err(), "a malformed URL must surface as an error");
}

#[test]
fn dropping_the_request_closes_its_connection() {
    if !in_direct_child("dropping_the_request_closes_its_connection") {
        return;
    }
    let (received_tx, received_rx) = mpsc::channel();
    let (closed_tx, closed_rx) = mpsc::channel();
    let server = TestServer::start(move |_, stream| {
        received_tx.send(()).expect("signal the request");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("read timeout");
        // Never answer; the read ends early only if the client hangs up.
        let closed = match stream.read(&mut [0; 1]) {
            Ok(_) => true,
            Err(error) => error.kind() == std::io::ErrorKind::ConnectionReset,
        };
        closed_tx.send(closed).expect("signal the close");
    });

    let request = client().get(&server.url("/hang"), AsyncBody::empty(), true);
    received_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the request reaches the server without being polled");
    drop(request);

    let closed = closed_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the server finishes waiting");
    assert!(closed, "dropping the request must close its connection");
}
