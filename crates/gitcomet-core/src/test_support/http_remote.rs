use super::git_fixture;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct HttpRemote {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    authorized: Arc<Mutex<Vec<String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

struct Served {
    git_dir: PathBuf,
    authorization: String,
    authorized: Arc<Mutex<Vec<String>>>,
}

impl HttpRemote {
    pub fn start(repository: &Path, username: &str, password: &str) -> Self {
        let mut update = git_fixture::git_command();
        git_fixture::apply_isolated_git_config_env(&mut update);
        let updated = update
            .arg("-C")
            .arg(repository)
            .arg("update-server-info")
            .status()
            .expect("run git update-server-info");
        assert!(updated.success(), "git update-server-info failed");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fixture HTTP server");
        let address = listener.local_addr().expect("fixture server address");
        let stopped = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stopped);
        let authorized = Arc::new(Mutex::new(Vec::new()));
        let served = Served {
            git_dir: repository.join(".git"),
            authorization: format!("Basic {}", base64(&format!("{username}:{password}"))),
            authorized: Arc::clone(&authorized),
        };
        let worker = std::thread::spawn(move || {
            loop {
                let (mut stream, _) = listener.accept().expect("accept fixture request");
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                served.answer(&mut stream);
            }
        });
        Self {
            address,
            stopped,
            authorized,
            worker: Some(worker),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}/repo.git", self.address)
    }

    pub fn authorized_requests(&self) -> Vec<String> {
        self.authorized
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for HttpRemote {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        self.worker
            .take()
            .expect("fixture worker")
            .join()
            .expect("fixture server stopped");
    }
}

impl Served {
    fn answer(&self, stream: &mut TcpStream) {
        let mut reader = BufReader::new(&mut *stream);
        let mut request = String::new();
        reader
            .read_line(&mut request)
            .expect("read fixture request");
        let mut authorized = false;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("read fixture header");
            let Some((name, value)) = header.trim().split_once(':') else {
                break;
            };
            if name.eq_ignore_ascii_case("authorization") {
                authorized = value.trim() == self.authorization;
            }
        }
        let (status, response) = if authorized {
            let mut words = request.split_whitespace();
            let method = words.next().expect("fixture request method");
            let target = words.next().expect("fixture request target");
            let path = target.split('?').next().expect("fixture URL path");
            let relative = path
                .strip_prefix("/repo.git/")
                .expect("fixture repository path");
            self.authorized
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{method} {relative}"));
            self.serve(relative)
        } else {
            ("401 Unauthorized", Vec::new())
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"fixture\"\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response.len(),
        )
        .expect("write fixture response headers");
        stream.write_all(&response).expect("write fixture response");
    }

    fn serve(&self, relative: &str) -> (&'static str, Vec<u8>) {
        assert!(relative.split('/').all(|part| part != ".."));
        match std::fs::read(self.git_dir.join(relative)) {
            Ok(file) => ("200 OK", file),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ("404 Not Found", Vec::new())
            }
            Err(error) => panic!("read fixture response: {error}"),
        }
    }
}

fn base64(text: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in text.as_bytes().chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (at, byte)| {
            bits | u32::from(*byte) << (16 - 8 * at)
        });
        for place in 0..4 {
            if place <= chunk.len() {
                encoded.push(char::from(
                    ALPHABET[(bits >> (18 - 6 * place) & 63) as usize],
                ));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_encoded_as_git_sends_it() {
        assert_eq!(
            base64("fixture-user:test-stored-secret"),
            "Zml4dHVyZS11c2VyOnRlc3Qtc3RvcmVkLXNlY3JldA=="
        );
        assert_eq!(base64("a:b"), "YTpi");
        assert_eq!(base64("ab:c"), "YWI6Yw==");
    }
}
