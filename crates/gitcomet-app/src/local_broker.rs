//! What processes of GitComet on one computer need to find each other and
//! talk: a descriptor file that says where the running one listens, a claim
//! that lets only one of them serve, and a connection that proves who
//! answers. The browser hands over repositories this way, and the merge tool
//! hands over files.

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const PORT_BASE: u16 = 42_000;
const PORT_SPAN: u16 = 20_000;
const PORT_CANDIDATES: u16 = 16;
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
pub(crate) const IO_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_WIRE_BYTES: usize = 1024 * 1024;
/// What a server that shuts down answers instead of serving.
pub(crate) const REJECTED_REPLY: &[u8] = b"rejected\n";

/// What distinguishes one kind of server from another on the same computer.
pub(crate) struct Protocol {
    pub(crate) version: u32,
    /// Mixed into the proof of the server, so one kind of server cannot
    /// answer for another.
    pub(crate) proof: &'static [u8],
    /// The name of the server's thread and of its temporary files.
    pub(crate) name: &'static str,
}

/// Where a running server listens, written to a file that only the user can
/// read.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct InstanceDescriptor {
    pub(crate) version: u32,
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) pid: u32,
    /// App id of the product that owns the server. Descriptors written before
    /// the field existed belong to GitComet.
    #[serde(default = "upstream_product_id")]
    pub(crate) product: String,
}

impl InstanceDescriptor {
    fn new(protocol: &Protocol, port: u16) -> Self {
        Self {
            version: protocol.version,
            port,
            token: Uuid::new_v4().simple().to_string(),
            pid: std::process::id(),
            product: this_product(),
        }
    }
}

pub(crate) fn upstream_product_id() -> String {
    gitcomet_core::identity::ProductIdentity::gitcomet()
        .app_id()
        .to_string()
}

pub(crate) fn this_product() -> String {
    gitcomet_core::identity::current().app_id().to_string()
}

/// A path as the platform has it, in a form that JSON can hold.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "encoding", content = "value", rename_all = "snake_case")]
pub(crate) enum WirePath {
    UnixBytes(Vec<u8>),
    WindowsWide(Vec<u16>),
    Utf8(String),
}

impl WirePath {
    pub(crate) fn from_path(path: &Path) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self::UnixBytes(path.as_os_str().as_bytes().to_vec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self::WindowsWide(path.as_os_str().encode_wide().collect())
        }
        #[cfg(not(any(unix, windows)))]
        {
            Self::Utf8(path.to_string_lossy().into_owned())
        }
    }

    pub(crate) fn into_path(self) -> io::Result<PathBuf> {
        let path = match self {
            Self::UnixBytes(bytes) => {
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStringExt;
                    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
                }
                #[cfg(not(unix))]
                {
                    let _ = bytes;
                    None
                }
            }
            Self::WindowsWide(wide) => {
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStringExt;
                    Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
                }
                #[cfg(not(windows))]
                {
                    let _ = wide;
                    None
                }
            }
            Self::Utf8(path) => Some(PathBuf::from(path)),
        };
        path.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "path encoding does not match this platform",
            )
        })
    }
}

/// Whether this process serves, or another one did what was asked.
pub(crate) enum Claim {
    /// Held for as long as the server runs, so no second one starts.
    Acquired(fs::File),
    Forwarded,
}

/// Waits up to `wait` for the right to serve at `descriptor_path`. While
/// another process has it, `forward` tries to hand the request to that one.
pub(crate) fn acquire_claim<E: From<io::Error>>(
    descriptor_path: &Path,
    wait: Duration,
    mut forward: impl FnMut() -> Result<bool, E>,
) -> Result<Claim, E> {
    let Some(parent) = descriptor_path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the descriptor path has no parent",
        )
        .into());
    };
    fs::create_dir_all(parent)?;
    let mut lock_name = descriptor_path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(PathBuf::from(lock_name))?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Claim::Acquired(file)),
            // std maps Windows' ERROR_LOCK_VIOLATION to WouldBlock as well, so
            // simultaneous launches retry on every platform.
            Err(TryLockError::WouldBlock) => {
                // The running server keeps the claim for its lifetime. Look
                // for its descriptor while publication is in progress instead
                // of waiting on the lock and missing the moment forwarding
                // becomes possible.
                if forward()? {
                    return Ok(Claim::Forwarded);
                }
                // A live server may never accept (protocol mismatch, deleted
                // descriptor); give up so the caller launches independently.
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the running instance did not accept the request",
                    )
                    .into());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

/// Binds one of the ports that belong to `descriptor_path`. With the claim
/// held, no other server of ours owns them, so an occupied one belongs to an
/// unrelated service: move on without waiting.
pub(crate) fn bind_candidate(descriptor_path: &Path) -> io::Result<(TcpListener, u16)> {
    let mut last_error = None;
    for port in candidate_ports(descriptor_path) {
        match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
            Ok(listener) => return Ok((listener, port)),
            Err(err) => last_error = Some(err),
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("no broker port is available")))
}

/// Accepts connections until it is dropped, which also removes the
/// descriptor.
pub(crate) struct BrokerServer {
    descriptor_path: PathBuf,
    descriptor: InstanceDescriptor,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    // Keep the interprocess ownership claim until the server and descriptor
    // have both been torn down. A missing or temporarily unreadable
    // descriptor must never let another process establish a second server.
    _claim: fs::File,
}

impl BrokerServer {
    /// Publishes where `listener` is and hands every connection to `handle`,
    /// which must not block for long.
    pub(crate) fn start(
        descriptor_path: &Path,
        (listener, port): (TcpListener, u16),
        claim: fs::File,
        protocol: &'static Protocol,
        handle: impl FnMut(TcpStream, &InstanceDescriptor) + Send + 'static,
    ) -> io::Result<Self> {
        let descriptor = InstanceDescriptor::new(protocol, port);
        write_descriptor(descriptor_path, &descriptor, protocol.name)?;
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let server_descriptor = descriptor.clone();
        let thread = thread::Builder::new()
            .name(protocol.name.to_string())
            .spawn(move || server_loop(listener, server_descriptor, server_stop, handle))?;
        Ok(Self {
            descriptor_path: descriptor_path.to_path_buf(),
            descriptor,
            stop,
            thread: Some(thread),
            _claim: claim,
        })
    }
}

impl Drop for BrokerServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the blocking accept without periodic idle polling. The server
        // checks `stop` before reading this connection.
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.descriptor.port);
        let _ = TcpStream::connect_timeout(&address.into(), CONNECT_TIMEOUT);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }

        let owns_descriptor = read_descriptor(&self.descriptor_path).is_some_and(|current| {
            current.port == self.descriptor.port && current.token == self.descriptor.token
        });
        if owns_descriptor {
            let _ = fs::remove_file(&self.descriptor_path);
        }
    }
}

fn server_loop(
    listener: TcpListener,
    descriptor: InstanceDescriptor,
    stop: Arc<AtomicBool>,
    mut handle: impl FnMut(TcpStream, &InstanceDescriptor),
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _address)) => {
                if stop.load(Ordering::Acquire) {
                    // A launch racing shutdown must not mistake the closed
                    // connection for a lost acknowledgement.
                    let _ = stream.write_all(REJECTED_REPLY);
                    break;
                }
                handle(stream, &descriptor);
            }
            Err(err) if accept_error_is_retryable(&err) => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
}

pub(crate) fn accept_error_is_retryable(_error: &io::Error) -> bool {
    // `accept` failures describe one attempt, not the viability of the bound
    // listener. This includes connection aborts and temporary process/system
    // descriptor exhaustion. Retrying with the loop's backoff keeps the live
    // broker claim paired with a live accept loop.
    true
}

/// Prepares a connection that a server accepted: the client learns who
/// answers it. Every read and write gets a time limit of `IO_TIMEOUT`.
pub(crate) fn greet_client(
    stream: &mut TcpStream,
    descriptor: &InstanceDescriptor,
    protocol: &Protocol,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    identify_server(stream, &descriptor.token, protocol)
}

/// Reads one line of JSON that a client sent.
pub(crate) fn read_request<T: serde::de::DeserializeOwned>(
    stream: &mut TcpStream,
) -> io::Result<T> {
    let mut line = String::new();
    let mut reader = BufReader::new(&mut *stream).take((MAX_WIRE_BYTES + 1) as u64);
    let bytes = reader.read_line(&mut line)?;
    if bytes == 0 || bytes > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid broker request length",
        ));
    }
    serde_json::from_str(&line).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Whether a request came from a client that read the descriptor of this
/// server.
pub(crate) fn authenticate(
    descriptor: &InstanceDescriptor,
    protocol: &Protocol,
    version: u32,
    token: &str,
    product: &str,
) -> io::Result<()> {
    if version != protocol.version
        || descriptor.version != protocol.version
        || token != descriptor.token
        || product != descriptor.product
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "broker authentication failed",
        ));
    }
    Ok(())
}

fn server_proof(token: &str, challenge: &[u8; 16], protocol: &Protocol) -> Hmac<Sha256> {
    let mut mac = Hmac::new_from_slice(token.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(protocol.proof);
    mac.update(challenge);
    mac
}

pub(crate) fn identify_server(
    stream: &mut TcpStream,
    token: &str,
    protocol: &Protocol,
) -> io::Result<()> {
    let mut challenge = [0; 16];
    stream.read_exact(&mut challenge)?;
    let proof = server_proof(token, &challenge, protocol);
    stream.write_all(&proof.finalize().into_bytes())
}

pub(crate) fn verify_server(
    stream: &mut TcpStream,
    token: &str,
    protocol: &Protocol,
) -> io::Result<()> {
    let challenge = Uuid::new_v4();
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.write_all(challenge.as_bytes())?;
    let mut proof = [0; 32];
    stream.read_exact(&mut proof)?;
    server_proof(token, challenge.as_bytes(), protocol)
        .verify_slice(&proof)
        .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "unrecognized broker"))
}

/// Connects to the server of `descriptor` and makes sure that it is the one
/// that wrote it.
pub(crate) fn connect_to_descriptor(
    descriptor: &InstanceDescriptor,
    protocol: &Protocol,
) -> io::Result<TcpStream> {
    if descriptor.version != protocol.version {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported broker protocol",
        ));
    }
    // Another product's server at this path must never receive our requests.
    if descriptor.product != this_product() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the broker belongs to another product",
        ));
    }
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, descriptor.port);
    let mut stream = TcpStream::connect_timeout(&address.into(), CONNECT_TIMEOUT)?;
    verify_server(&mut stream, &descriptor.token, protocol)?;
    Ok(stream)
}

pub(crate) fn read_descriptor(path: &Path) -> Option<InstanceDescriptor> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn write_descriptor(
    path: &Path,
    descriptor: &InstanceDescriptor,
    name: &str,
) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the descriptor path has no parent",
        ));
    };
    fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(
        ".{name}-{}-{}.tmp",
        std::process::id(),
        Uuid::new_v4().simple()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    serde_json::to_writer(&mut file, descriptor).map_err(io::Error::other)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);

    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            // Windows cannot atomically replace an existing file. The short
            // gap is tolerated because clients retry descriptor reads.
            let _ = fs::remove_file(path);
            fs::rename(&temporary, path).map_err(|_| first_err)
        }
    }
}

pub(crate) fn first_candidate_port(path: &Path) -> u16 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in path.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    PORT_BASE + (hash % u64::from(PORT_SPAN)) as u16
}

pub(crate) fn candidate_ports(path: &Path) -> impl Iterator<Item = u16> {
    let first_port = first_candidate_port(path);
    (0..PORT_CANDIDATES)
        .map(move |offset| PORT_BASE + (first_port - PORT_BASE + offset) % PORT_SPAN)
}
