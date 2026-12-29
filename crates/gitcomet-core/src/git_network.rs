//! How Git reaches HTTP and HTTPS remotes: the proxy policy GitComet applies
//! to each Git command it starts.
//!
//! The policy travels in the command's environment only. Git configuration
//! files are never written, and the proxy URL is never put on a command line,
//! where other local users could read it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// The proxy variables curl and Git LFS read, in both spellings: curl only
/// reads the lower-case `http_proxy`, Go programs prefer upper case.
const PROXY_VARIABLES: [&str; 6] = [
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
];
const NO_PROXY_VARIABLES: [&str; 2] = ["no_proxy", "NO_PROXY"];

/// How Git reaches HTTP and HTTPS remotes.
#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProxyPolicy {
    /// Leave the environment and the user's Git configuration in charge.
    #[default]
    System,
    /// Connect without a proxy, even when one is configured elsewhere.
    Direct,
    /// Use this proxy, except for the bypass hosts.
    Custom {
        url: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bypass: Vec<String>,
    },
}

impl ProxyPolicy {
    /// A custom policy from what the user typed, validated.
    pub fn custom(url: &str, bypass: &str) -> Result<Self, ProxyUrlError> {
        let url = url.trim();
        validate_proxy_url(url)?;
        Ok(Self::Custom {
            url: url.to_owned(),
            bypass: parse_bypass_list(bypass)?,
        })
    }

    /// Whether a stored policy is still one GitComet accepts.
    pub fn validate(&self) -> Result<(), ProxyUrlError> {
        match self {
            Self::System | Self::Direct => Ok(()),
            Self::Custom { url, bypass } => {
                validate_proxy_url(url)?;
                bypass
                    .iter()
                    .try_for_each(|host| validate_bypass_host(host))
            }
        }
    }

    /// A short description, such as `Direct` or `Custom: http://proxy:8080`.
    pub fn label(&self) -> String {
        match self {
            Self::System => "Follow system and Git settings".to_owned(),
            Self::Direct => "Direct".to_owned(),
            Self::Custom { url, .. } => format!("Custom: {}", mask_proxy_url(url)),
        }
    }

    /// The bypass list as the user edits it.
    pub fn bypass_text(&self) -> String {
        match self {
            Self::Custom { bypass, .. } => bypass.join(", "),
            _ => String::new(),
        }
    }

    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Custom { url, .. } => Some(url),
            _ => None,
        }
    }
}

/// Why a proxy URL or bypass host was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProxyUrlError {
    Empty,
    Whitespace,
    Scheme,
    Password,
    Host,
    Ipv6Brackets,
    Port,
    Path,
    BypassHost,
}

impl fmt::Display for ProxyUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "Enter a proxy URL, such as http://127.0.0.1:8080.",
            Self::Whitespace => "Remove the spaces from the proxy URL.",
            Self::Scheme => "Start the proxy URL with http://, https://, socks5:// or socks5h://.",
            Self::Password => {
                "Remove the password from the proxy URL. Git asks your credential helper for it."
            }
            Self::Host => "Enter the proxy's host name or IP address.",
            Self::Ipv6Brackets => "Put an IPv6 address in brackets, such as http://[::1]:8080.",
            Self::Port => "Add the proxy's port, a number from 1 to 65535, such as :8080.",
            Self::Path => "Remove the path after the proxy's port.",
            Self::BypassHost => {
                "Separate bypass hosts with commas, such as localhost, .example.com, 10.0.0.0/8."
            }
        })
    }
}

impl std::error::Error for ProxyUrlError {}

/// The parts of a valid proxy URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProxyEndpoint {
    pub scheme: String,
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
}

/// Accepts `scheme://[user@]host:port[/]` with an http, https, socks5 or
/// socks5h scheme. A password is refused: the URL is stored in plain JSON,
/// and Git asks the credential helper for the proxy password instead.
pub fn validate_proxy_url(url: &str) -> Result<ProxyEndpoint, ProxyUrlError> {
    if url.is_empty() {
        return Err(ProxyUrlError::Empty);
    }
    if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(ProxyUrlError::Whitespace);
    }
    let (scheme, rest) = url.split_once("://").ok_or(ProxyUrlError::Scheme)?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h") {
        return Err(ProxyUrlError::Scheme);
    }
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if !matches!(path, "" | "/") {
        return Err(ProxyUrlError::Path);
    }
    let (user, host_port) = match authority.rsplit_once('@') {
        Some((userinfo, _)) if userinfo.contains(':') => return Err(ProxyUrlError::Password),
        Some((userinfo, host_port)) => ((!userinfo.is_empty()).then_some(userinfo), host_port),
        None => (None, authority),
    };
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']').ok_or(ProxyUrlError::Host)?;
        if host.is_empty()
            || !host
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() || ":.".contains(ch))
        {
            return Err(ProxyUrlError::Host);
        }
        (host, after.strip_prefix(':').ok_or(ProxyUrlError::Port)?)
    } else {
        if host_port.matches(':').count() > 1 {
            return Err(ProxyUrlError::Ipv6Brackets);
        }
        let (host, port) = host_port.split_once(':').ok_or(ProxyUrlError::Port)?;
        let valid = |ch: char| ch.is_ascii_alphanumeric() || "-._".contains(ch);
        if host.is_empty() || !host.chars().all(valid) {
            return Err(ProxyUrlError::Host);
        }
        (host, port)
    };
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or(ProxyUrlError::Port)?;
    Ok(ProxyEndpoint {
        scheme,
        user: user.map(str::to_owned),
        host: host.to_owned(),
        port,
    })
}

/// Splits a bypass list on commas and whitespace. Entries are host names,
/// `.domain` suffixes, IP addresses, CIDR ranges or `*`, as curl reads them.
pub fn parse_bypass_list(text: &str) -> Result<Vec<String>, ProxyUrlError> {
    let mut hosts = Vec::new();
    for host in text.split(|ch: char| ch == ',' || ch.is_whitespace()) {
        if host.is_empty() {
            continue;
        }
        validate_bypass_host(host)?;
        if !hosts
            .iter()
            .any(|known: &String| known.eq_ignore_ascii_case(host))
        {
            hosts.push(host.to_owned());
        }
    }
    Ok(hosts)
}

fn validate_bypass_host(host: &str) -> Result<(), ProxyUrlError> {
    let valid = |ch: char| ch.is_ascii_alphanumeric() || "-._:/[]*".contains(ch);
    if host.is_empty() || !host.chars().all(valid) {
        return Err(ProxyUrlError::BypassHost);
    }
    Ok(())
}

/// The host of an HTTP or HTTPS URL, without the brackets of an IPv6 address.
fn url_host(url: &str) -> Option<&str> {
    let (_, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_port)| host_port);
    match host_port.strip_prefix('[') {
        Some(bracketed) => bracketed.split_once(']').map(|(host, _)| host),
        None => host_port.split(':').next(),
    }
}

/// Whether the bypass list covers `host`, the way curl reads it: a name also
/// covers its subdomains, and `*` covers everything only when it stands alone.
fn bypass_covers(bypass: &[String], host: &str) -> bool {
    if matches!(bypass, [only] if only == "*") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(address) => bypass.iter().any(|entry| covers_address(entry, address)),
        Err(_) => bypass.iter().any(|entry| covers_name(entry, host)),
    }
}

fn covers_name(entry: &str, host: &str) -> bool {
    let entry = entry.strip_suffix('.').unwrap_or(entry);
    let entry = entry.strip_prefix('.').unwrap_or(entry);
    let host = host.strip_suffix('.').unwrap_or(host);
    let (entry, host) = (entry.as_bytes(), host.as_bytes());
    let Some(at) = host.len().checked_sub(entry.len()) else {
        return false;
    };
    host[at..].eq_ignore_ascii_case(entry) && (at == 0 || host[at - 1] == b'.')
}

/// An address on its own, or a range such as `10.0.0.0/8`.
fn covers_address(entry: &str, address: IpAddr) -> bool {
    let (network, bits) = entry.split_once('/').unwrap_or((entry, ""));
    let (address, network, width) =
        match (address, network.trim_matches(['[', ']']).parse::<IpAddr>()) {
            (IpAddr::V4(address), Ok(IpAddr::V4(network))) => {
                let wide = |address: Ipv4Addr| u128::from(address.to_bits());
                (wide(address), wide(network), 32)
            }
            (IpAddr::V6(address), Ok(IpAddr::V6(network))) => {
                (address.to_bits(), network.to_bits(), 128)
            }
            _ => return false,
        };
    let bits = bits
        .parse::<u32>()
        .ok()
        .filter(|bits| *bits != 0)
        .unwrap_or(width);
    bits <= width && (address ^ network) >> (width - bits) == 0
}

/// Masks the password of every URL in `text`, such as Git's error output:
/// `http://user:secret@proxy:8080` becomes `http://user:***@proxy:8080`.
pub fn mask_proxy_url(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find("://") {
        let (before, after) = rest.split_at(index + 3);
        out.push_str(before);
        let end = after
            .find(|ch: char| ch.is_whitespace() || "/?#\"'<>()[]{},;`".contains(ch))
            .unwrap_or(after.len());
        // `[` can open an IPv6 host, which never holds the userinfo.
        let authority = &after[..end];
        match authority.rsplit_once('@') {
            Some((userinfo, host)) => match userinfo.split_once(':') {
                Some((user, _)) => {
                    out.push_str(user);
                    out.push_str(":***@");
                    out.push_str(host);
                }
                None => out.push_str(authority),
            },
            None => out.push_str(authority),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// The global policy and the rules of single repositories, by folder.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProxyRouting {
    pub global: ProxyPolicy,
    repositories: BTreeMap<PathBuf, ProxyPolicy>,
}

impl ProxyRouting {
    /// Sets or clears the rule of the repository at `path`, for commands run
    /// in that folder or below it.
    pub fn set_repository(&mut self, path: &Path, rule: Option<ProxyPolicy>) {
        let path = routing_key(path);
        match rule {
            Some(rule) => {
                self.repositories.insert(path, rule);
            }
            None => {
                self.repositories.remove(&path);
            }
        }
    }

    /// The rule of the deepest repository folder containing `workdir`, whole
    /// components compared, else the global policy.
    pub fn policy_for(&self, workdir: Option<&Path>) -> &ProxyPolicy {
        let Some(workdir) = workdir.filter(|_| !self.repositories.is_empty()) else {
            return &self.global;
        };
        let workdir = routing_key(workdir);
        self.repositories
            .iter()
            .filter(|(path, _)| workdir.starts_with(path))
            .max_by_key(|(path, _)| path.components().count())
            .map_or(&self.global, |(_, rule)| rule)
    }

    /// The repository's own rule, without falling back to the global one.
    pub fn repository_rule(&self, path: &Path) -> Option<&ProxyPolicy> {
        self.repositories.get(&routing_key(path))
    }
}

/// Paths are compared canonical, so `C:\Repo` and `c:\repo\.` match.
fn routing_key(path: &Path) -> PathBuf {
    crate::path_utils::canonicalize_or_original(path.to_owned())
}

fn routing() -> &'static RwLock<ProxyRouting> {
    static ROUTING: OnceLock<RwLock<ProxyRouting>> = OnceLock::new();
    ROUTING.get_or_init(Default::default)
}

/// Installs the global policy. A stored policy that no longer validates, for
/// example one edited by hand, falls back to following the system.
pub fn install_global_proxy(policy: ProxyPolicy) -> ProxyPolicy {
    let policy = if policy.validate().is_ok() {
        policy
    } else {
        ProxyPolicy::System
    };
    routing().write().unwrap_or_else(|e| e.into_inner()).global = policy.clone();
    policy
}

pub fn global_proxy() -> ProxyPolicy {
    routing()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .global
        .clone()
}

/// Sets or clears a repository's rule. Commands started afterwards use it.
pub fn set_repository_proxy(path: &Path, rule: Option<ProxyPolicy>) {
    let rule = rule.filter(|rule| rule.validate().is_ok());
    routing()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .set_repository(path, rule);
}

/// The policy for a command run in `workdir`, or the global one.
pub fn effective_proxy(workdir: Option<&Path>) -> ProxyPolicy {
    routing()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .policy_for(workdir)
        .clone()
}

/// Applies the policy for `workdir` (the global one for `None`) to `command`.
pub fn apply_proxy(command: &mut Command, workdir: Option<&Path>) {
    apply_proxy_policy(command, &effective_proxy(workdir));
}

/// Sets `policy` on `command`'s environment, as described on [`ProxyPolicy`].
pub fn apply_proxy_policy(command: &mut Command, policy: &ProxyPolicy) {
    match policy {
        ProxyPolicy::System => {}
        ProxyPolicy::Direct => {
            for name in PROXY_VARIABLES {
                command.env_remove(name);
            }
            for name in NO_PROXY_VARIABLES {
                command.env(name, "*");
            }
            // Overrides an `http.proxy` in the user's Git configuration.
            push_config(command, "http.proxy", "");
        }
        ProxyPolicy::Custom { url, bypass } => {
            for name in PROXY_VARIABLES {
                command.env(name, url);
            }
            let bypass = bypass.join(",");
            for name in NO_PROXY_VARIABLES {
                if bypass.is_empty() {
                    command.env_remove(name);
                } else {
                    command.env(name, &bypass);
                }
            }
            push_config(command, "http.proxy", url);
        }
    }
}

/// Adds one configuration value through `GIT_CONFIG_COUNT`, after any the
/// command or GitComet's own environment already carries.
fn push_config(command: &mut Command, key: &str, value: &str) {
    let set = command
        .get_envs()
        .find(|(name, _)| env_name_eq(name, "GIT_CONFIG_COUNT"))
        .map(|(_, value)| value.map(OsStr::to_owned));
    let count = set
        .unwrap_or_else(|| std::env::var_os("GIT_CONFIG_COUNT"))
        .and_then(|count| count.to_str()?.trim().parse::<usize>().ok())
        .unwrap_or(0);
    command
        .env(format!("GIT_CONFIG_KEY_{count}"), key)
        .env(format!("GIT_CONFIG_VALUE_{count}"), value)
        .env("GIT_CONFIG_COUNT", (count + 1).to_string());
}

fn env_name_eq(name: &OsStr, expected: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(expected)
    } else {
        name == expected
    }
}

/// Why the proxy could not be reached.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProxyProbeError {
    Resolve { host: String, detail: String },
    Connect { endpoint: String, detail: String },
    TimedOut { endpoint: String },
    Cancelled,
}

impl fmt::Display for ProxyProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resolve { host, detail } => {
                write!(f, "Cannot find the proxy host {host}: {detail}")
            }
            Self::Connect { endpoint, detail } => {
                write!(f, "Cannot connect to the proxy at {endpoint}: {detail}")
            }
            Self::TimedOut { endpoint } => {
                write!(
                    f,
                    "Cannot connect to the proxy at {endpoint}: it did not answer in time"
                )
            }
            Self::Cancelled => f.write_str("The connection test was cancelled"),
        }
    }
}

/// Time allowed for each address of the proxy host.
pub const PROXY_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Resolves the proxy host and opens a TCP connection to it, trying each
/// address for up to [`PROXY_CONNECT_TIMEOUT`] and never past `deadline`.
pub fn probe_proxy(
    endpoint: &ProxyEndpoint,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<Duration, ProxyProbeError> {
    let started = Instant::now();
    let display = if endpoint.host.contains(':') {
        format!("[{}]:{}", endpoint.host, endpoint.port)
    } else {
        format!("{}:{}", endpoint.host, endpoint.port)
    };
    let addresses: Vec<SocketAddr> = (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .map_err(|error| ProxyProbeError::Resolve {
            host: endpoint.host.clone(),
            detail: error.to_string(),
        })?
        .collect();
    let mut last = ProxyProbeError::Resolve {
        host: endpoint.host.clone(),
        detail: "no addresses".to_owned(),
    };
    for address in addresses {
        if cancelled() {
            return Err(ProxyProbeError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ProxyProbeError::TimedOut { endpoint: display });
        }
        match TcpStream::connect_timeout(&address, remaining.min(PROXY_CONNECT_TIMEOUT)) {
            Ok(_) => return Ok(started.elapsed()),
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                last = ProxyProbeError::TimedOut {
                    endpoint: display.clone(),
                }
            }
            Err(error) => {
                last = ProxyProbeError::Connect {
                    endpoint: display.clone(),
                    detail: error.to_string(),
                }
            }
        }
    }
    Err(last)
}

/// Time allowed for Git in a connection test.
pub const CONNECTION_TEST_BUDGET: Duration = Duration::from_secs(10);

/// How a tested command goes to the remote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionRoute {
    Proxy,
    Direct,
    /// Past the custom proxy, whose bypass list covers the host.
    Bypass,
    /// However Git's own configuration and the environment say.
    System,
}

impl ConnectionRoute {
    /// The way to the remote at `url` under `policy`.
    pub fn for_remote(url: &str, policy: &ProxyPolicy) -> Self {
        match policy {
            ProxyPolicy::System => Self::System,
            ProxyPolicy::Direct => Self::Direct,
            ProxyPolicy::Custom { bypass, .. }
                if url_host(url).is_some_and(|host| bypass_covers(bypass, host)) =>
            {
                Self::Bypass
            }
            ProxyPolicy::Custom { .. } => Self::Proxy,
        }
    }
}

/// What a repository's connection test found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteConnectionTest {
    Reached {
        remote: String,
        route: ConnectionRoute,
        elapsed: Duration,
    },
    NoHttpRemote,
    ProxyUnreachable(ProxyProbeError),
    RemoteFailed {
        remote: String,
        detail: String,
    },
}

impl RemoteConnectionTest {
    pub fn succeeded(&self) -> bool {
        matches!(self, Self::Reached { .. })
    }

    /// One line for the settings page, with any password masked.
    pub fn message(&self) -> String {
        let text = match self {
            Self::Reached {
                remote,
                route,
                elapsed,
            } => {
                let how = match route {
                    ConnectionRoute::Proxy => " through the proxy",
                    ConnectionRoute::Direct => " directly",
                    ConnectionRoute::Bypass => ", which is on the bypass list",
                    ConnectionRoute::System => "",
                };
                format!("Reached {remote}{how} ({} ms)", elapsed.as_millis())
            }
            Self::NoHttpRemote => "No HTTP or HTTPS remote to test".to_owned(),
            Self::ProxyUnreachable(error) => error.to_string(),
            Self::RemoteFailed { remote, detail } => format!("Cannot reach {remote}: {detail}"),
        };
        mask_proxy_url(&text)
    }
}

/// The remote a connection test uses: `origin` when it is HTTP or HTTPS,
/// else the first such remote. SSH remotes ignore the proxy settings.
pub fn http_remote_for_test(remotes: &[crate::domain::Remote]) -> Option<&crate::domain::Remote> {
    let http = |remote: &&crate::domain::Remote| {
        remote.url.as_deref().is_some_and(|url| {
            let url = url.trim_start().to_ascii_lowercase();
            url.starts_with("http://") || url.starts_with("https://")
        })
    };
    remotes
        .iter()
        .filter(http)
        .find(|remote| remote.name == "origin")
        .or_else(|| remotes.iter().find(http))
}
