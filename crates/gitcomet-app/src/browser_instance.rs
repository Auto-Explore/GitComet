use crate::local_broker::{
    BrokerServer, Claim, InstanceDescriptor, Protocol, REJECTED_REPLY, WirePath, acquire_claim,
    authenticate, bind_candidate, connect_to_descriptor, greet_client, read_descriptor,
    read_request, upstream_product_id,
};
use gitcomet_ui_gpui::{BrowserOpenRequest, BrowserOpenTarget};
use gitcomet_ui_gpui::{BrowserRequestReceiver, BrowserRequestSender, browser_request_channel};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PROTOCOL_VERSION: u32 = 2;
static PROTOCOL: Protocol = Protocol {
    version: PROTOCOL_VERSION,
    proof: b"browser-instance-server-v2",
    name: "browser-instance-broker",
};
const CLAIM_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const INSTANCE_FILE_ENV: &str = "GITCOMET_BROWSER_INSTANCE_FILE";
const OK_REPLY: &[u8] = b"ok\n";

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum WireTarget {
    ExistingWindow,
    NewWindow,
}

impl From<BrowserOpenTarget> for WireTarget {
    fn from(value: BrowserOpenTarget) -> Self {
        match value {
            BrowserOpenTarget::ExistingWindow => Self::ExistingWindow,
            BrowserOpenTarget::NewWindow => Self::NewWindow,
        }
    }
}

impl From<WireTarget> for BrowserOpenTarget {
    fn from(value: WireTarget) -> Self {
        match value {
            WireTarget::ExistingWindow => Self::ExistingWindow,
            WireTarget::NewWindow => Self::NewWindow,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct WireRequest {
    version: u32,
    token: String,
    #[serde(default = "upstream_product_id")]
    product: String,
    path: Option<WirePath>,
    target: WireTarget,
}

pub(crate) enum StartResult {
    Forwarded,
    Primary(PrimaryBrowserInstance),
}

#[derive(Debug)]
pub(crate) enum StartError {
    Broker(io::Error),
    Forward(io::Error),
}

impl From<io::Error> for StartError {
    fn from(error: io::Error) -> Self {
        Self::Broker(error)
    }
}

pub(crate) struct PrimaryBrowserInstance {
    requests: Option<BrowserRequestReceiver>,
    _server: BrokerServer,
}

impl PrimaryBrowserInstance {
    pub(crate) fn take_requests(&mut self) -> Option<BrowserRequestReceiver> {
        self.requests.take()
    }
}

pub(crate) fn normalize_browser_path(path: Option<PathBuf>) -> Option<PathBuf> {
    path.map(|path| {
        let absolute = if path.is_relative() {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        } else {
            path
        };
        gitcomet_core::path_utils::canonicalize_or_original(absolute)
    })
}

fn descriptor_path() -> io::Result<PathBuf> {
    std::env::var_os(INSTANCE_FILE_ENV)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(gitcomet_state::session::browser_instance_file_path)
        .ok_or_else(|| io::Error::other("no per-user state directory is available"))
}

pub(crate) fn forward_if_running(request: impl FnOnce() -> BrowserOpenRequest) -> io::Result<bool> {
    let Ok(path) = descriptor_path() else {
        return Ok(false);
    };
    forward_if_running_at(&path, request)
}

// Ok(false): nothing was delivered. Err: the request may have been delivered.
fn forward_if_running_at(
    descriptor_path: &Path,
    request: impl FnOnce() -> BrowserOpenRequest,
) -> io::Result<bool> {
    let Some(descriptor) = read_descriptor(descriptor_path) else {
        return Ok(false);
    };
    let Ok(stream) = connect_to_descriptor(&descriptor, &PROTOCOL) else {
        return Ok(false);
    };
    match send_request(stream, &descriptor, &request()) {
        Ok(delivered) => Ok(delivered),
        // No reply may mean a lost acknowledgement, so never resend unless
        // the descriptor's process is gone and the descriptor is stale.
        Err(_) if !crate::process_liveness::process_is_running(descriptor.pid) => Ok(false),
        Err(error) => Err(error),
    }
}

/// `probed`: this process has just found no browser to forward to with
/// [`forward_if_running`], so arbitration starts at the claim instead of
/// connecting to the same, possibly stale, descriptor again. A live browser
/// holds the claim for its whole life and a claim waiter forwards to it.
pub(crate) fn start_or_forward(
    request: BrowserOpenRequest,
    probed: bool,
) -> Result<StartResult, StartError> {
    let descriptor_path = descriptor_path()?;
    if probed {
        claim_or_forward_at(&descriptor_path, request, CLAIM_WAIT_TIMEOUT)
    } else {
        start_or_forward_at(&descriptor_path, request, CLAIM_WAIT_TIMEOUT)
    }
}

fn start_or_forward_at(
    descriptor_path: &Path,
    request: BrowserOpenRequest,
    claim_wait: Duration,
) -> Result<StartResult, StartError> {
    if forward_if_running_at(descriptor_path, || request.clone()).map_err(StartError::Forward)? {
        return Ok(StartResult::Forwarded);
    }
    claim_or_forward_at(descriptor_path, request, claim_wait)
}

fn claim_or_forward_at(
    descriptor_path: &Path,
    request: BrowserOpenRequest,
    claim_wait: Duration,
) -> Result<StartResult, StartError> {
    // Binding a candidate and publishing its descriptor are separate
    // operations. Serialize that interval across processes so a contender
    // cannot time out on the bound port, choose another one, and become a
    // second primary while the first process is merely preempted in between.
    let claim = match acquire_browser_instance_claim(descriptor_path, &request, claim_wait)? {
        Claim::Acquired(claim) => claim,
        Claim::Forwarded => return Ok(StartResult::Forwarded),
    };
    let (listener, port) = bind_candidate(descriptor_path)?;
    start_primary(descriptor_path, listener, port, claim).map_err(StartError::Broker)
}

fn acquire_browser_instance_claim(
    descriptor_path: &Path,
    request: &BrowserOpenRequest,
    claim_wait: Duration,
) -> Result<Claim, StartError> {
    acquire_claim(descriptor_path, claim_wait, || {
        forward_if_running_at(descriptor_path, || request.clone()).map_err(StartError::Forward)
    })
}

fn start_primary(
    descriptor_path: &Path,
    listener: TcpListener,
    port: u16,
    claim: fs::File,
) -> io::Result<StartResult> {
    let (requests_tx, requests_rx) = browser_request_channel();
    let server = BrokerServer::start(
        descriptor_path,
        (listener, port),
        claim,
        &PROTOCOL,
        move |stream, descriptor| {
            let _ = handle_connection(stream, descriptor, &requests_tx);
        },
    )?;
    Ok(StartResult::Primary(PrimaryBrowserInstance {
        requests: Some(requests_rx),
        _server: server,
    }))
}

fn handle_connection(
    mut stream: TcpStream,
    descriptor: &InstanceDescriptor,
    requests: &BrowserRequestSender,
) -> io::Result<()> {
    greet_client(&mut stream, descriptor, &PROTOCOL)?;
    if let Err(error) = enqueue_request(&mut stream, descriptor, requests) {
        // Nothing was queued: say so, so the client may start a primary
        // instead of guessing whether the request was delivered.
        let _ = stream.write_all(REJECTED_REPLY);
        return Err(error);
    }
    stream.write_all(OK_REPLY)?;
    stream.flush()
}

fn enqueue_request(
    stream: &mut TcpStream,
    descriptor: &InstanceDescriptor,
    requests: &BrowserRequestSender,
) -> io::Result<()> {
    let request: WireRequest = read_request(stream)?;
    authenticate(
        descriptor,
        &PROTOCOL,
        request.version,
        &request.token,
        &request.product,
    )?;
    let path = request.path.map(WirePath::into_path).transpose()?;
    if requests
        .try_send(BrowserOpenRequest {
            path,
            target: request.target.into(),
        })
        .is_err()
    {
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "browser request receiver is closed",
        ));
    }
    Ok(())
}

#[cfg(test)]
fn forward_request(
    descriptor: &InstanceDescriptor,
    request: &BrowserOpenRequest,
) -> io::Result<()> {
    if send_request(
        connect_to_descriptor(descriptor, &PROTOCOL)?,
        descriptor,
        request,
    )? {
        Ok(())
    } else {
        Err(io::Error::other("browser broker rejected the request"))
    }
}

fn send_request(
    mut stream: TcpStream,
    descriptor: &InstanceDescriptor,
    request: &BrowserOpenRequest,
) -> io::Result<bool> {
    let wire = WireRequest {
        version: PROTOCOL_VERSION,
        token: descriptor.token.clone(),
        product: descriptor.product.clone(),
        path: request.path.as_deref().map(WirePath::from_path),
        target: request.target.into(),
    };
    let mut line = serde_json::to_vec(&wire)?;
    line.push(b'\n');
    // The broker queues a request only once it has read the whole line, so
    // a failure before the line is out (a broker closing its listener as it
    // shuts down, say) delivered nothing.
    let sent = stream.write_all(&line).and_then(|()| stream.flush());
    if sent.is_err() {
        return Ok(false);
    }

    let mut response = Vec::new();
    let reply_limit = OK_REPLY.len().max(REJECTED_REPLY.len()) as u64;
    match BufReader::new(stream)
        .take(reply_limit)
        .read_until(b'\n', &mut response)
    {
        Ok(_) => {}
        // A reset comes from a peer that closed with the request unread, or
        // whose process ended: nothing will act on the request either way.
        Err(error) if error.kind() == io::ErrorKind::ConnectionReset => return Ok(false),
        Err(error) => return Err(error),
    }
    if response == OK_REPLY {
        Ok(true)
    } else if OK_REPLY.starts_with(&response) {
        // Silence or a cut-off "ok": the request may have been queued.
        Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "browser broker did not acknowledge the request",
        ))
    } else {
        // A rejection, or a reply our broker never sends (another service).
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
