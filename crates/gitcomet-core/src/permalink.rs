//! Forge permalink generation.
//!
//! Turns a repository's `origin` remote URL (SSH or HTTPS) into a web URL for
//! a specific commit or file on the hosting forge (GitHub, GitLab, Bitbucket,
//! Azure DevOps, Gitea/Codeberg, AWS CodeCommit, or any GitHub-style forge
//! such as a self-hosted Gitea instance), or into the repository page itself.
//! An SSH host alias goes through the user's `ssh_config` to the host it
//! names.

use crate::domain::{Remote, RemoteBranch};
use crate::issue_links::IssueLink;
use crate::ssh_config::SshConfig;
use std::borrow::Cow;

/// The forge URL shapes GitComet knows how to generate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ForgeKind {
    GitHub,
    GitLab,
    Bitbucket,
    /// Azure DevOps (`dev.azure.com` and the legacy `*.visualstudio.com`
    /// hosts). Unlike the other forges, files are addressed with a `path`
    /// query parameter instead of a `blob` path segment.
    AzureDevOps,
    /// Hosted Gitea instances (`codeberg.org`, `gitea.com`, …). Files use the
    /// canonical `src/branch/<ref>` / `src/commit/<sha>` paths.
    Gitea,
    /// AWS CodeCommit. The git remote lives on
    /// `git-codecommit.<region>.amazonaws.com` while the web console is under
    /// `<region>.console.aws.amazon.com/codesuite/codecommit/…`.
    CodeCommit,
    /// Any other host; GitHub-style `/{owner}/{repo}/…` paths are the
    /// de-facto standard shared by Gitea, Codeberg, and friends.
    Generic,
}

/// Parsed web root of a remote, e.g. `https://github.com/Auto-Explore/GitComet`.
#[derive(Debug, Eq, PartialEq)]
struct ForgeWebBase {
    kind: ForgeKind,
    web_root: String,
}

impl ForgeWebBase {
    /// The part after the host, e.g. `Auto-Explore/GitComet`.
    fn repository(&self) -> &str {
        self.web_root.splitn(4, '/').nth(3).unwrap_or_default()
    }
}

/// The remote web links should be based on: `origin` when present, otherwise
/// the first remote that has a URL.
pub fn origin_remote(remotes: &[Remote]) -> Option<&Remote> {
    remotes
        .iter()
        .find(|remote| remote.name == "origin")
        .or_else(|| remotes.iter().find(|remote| remote.url.is_some()))
}

/// Web permalink for a commit, e.g.
/// `https://github.com/Auto-Explore/GitComet/commit/<sha>`.
pub fn commit_permalink(remotes: &[Remote], ssh: &SshConfig, sha: &str) -> Option<String> {
    let base = web_base(remotes, ssh)?;
    let sha = sha.trim();
    if sha.is_empty() {
        return None;
    }
    Some(match base.kind {
        ForgeKind::GitHub | ForgeKind::Generic | ForgeKind::Gitea | ForgeKind::CodeCommit => {
            format!("{}/commit/{sha}", base.web_root)
        }
        ForgeKind::GitLab => format!("{}/-/commit/{sha}", base.web_root),
        ForgeKind::Bitbucket => format!("{}/commits/{sha}", base.web_root),
        ForgeKind::AzureDevOps => format!("{}/commit/{sha}", base.web_root),
    })
}

/// Whether a branch exists on the remote that web links are based on. A
/// branch-only permalink (`blob/<branch>`) only resolves while the branch is
/// on the forge; for a local-only branch (never pushed) it would point at a
/// nonexistent source, so callers should suppress the permalink action.
/// Matching is done against the permalink remote specifically: a branch pushed
/// to a *different* remote still has no counterpart on the forge the link
/// targets.
pub fn branch_exists_on_permalink_remote(
    remotes: &[Remote],
    remote_branches: &[RemoteBranch],
    branch: &str,
) -> bool {
    let Some(remote) = origin_remote(remotes) else {
        return false;
    };
    remote_branches
        .iter()
        .any(|remote_branch| remote_branch.remote == remote.name && remote_branch.name == branch)
}

/// Web permalink for a file at a given reference (commit sha or branch name),
/// e.g. `https://github.com/Auto-Explore/GitComet/blob/<ref>/src/main.rs` or
/// `https://dev.azure.com/…/_git/repo?path=/src/main.rs&version=GB<ref>`.
/// The path must be repository-relative; backslashes and URL-unsafe characters
/// are normalized/percent-encoded. URL-unsafe characters in the reference are
/// percent-encoded too: a branch may be named `fix/#123`.
pub fn file_permalink(
    remotes: &[Remote],
    ssh: &SshConfig,
    reference: &str,
    path: &str,
) -> Option<String> {
    let base = web_base(remotes, ssh)?;
    let reference = reference.trim();
    let path = path.trim();
    if reference.is_empty() || path.is_empty() {
        return None;
    }
    let encoded_path = encode_path(path);
    let encoded_ref = encode_path(reference);
    Some(match base.kind {
        ForgeKind::GitHub | ForgeKind::Generic => {
            format!("{}/blob/{encoded_ref}/{encoded_path}", base.web_root)
        }
        ForgeKind::GitLab => format!("{}/-/blob/{encoded_ref}/{encoded_path}", base.web_root),
        ForgeKind::Bitbucket => {
            format!("{}/src/{encoded_ref}/{encoded_path}", base.web_root)
        }
        ForgeKind::Gitea => {
            // Gitea's canonical file URL distinguishes branches (`src/branch`)
            // from commits (`src/commit`).
            let ref_kind = if is_full_sha(reference) {
                "commit"
            } else {
                "branch"
            };
            format!(
                "{}/src/{ref_kind}/{encoded_ref}/{encoded_path}",
                base.web_root
            )
        }
        ForgeKind::CodeCommit => {
            // CodeCommit browses branches via `refs/heads/…` and commits by
            // their id, with `--` separating the reference from the path.
            let browse_ref = if is_full_sha(reference) {
                encoded_ref
            } else {
                format!("refs/heads/{encoded_ref}")
            };
            format!("{}/browse/{browse_ref}/--/{encoded_path}", base.web_root)
        }
        ForgeKind::AzureDevOps => {
            // Azure DevOps addresses the version in a query parameter and
            // needs to know whether the reference is a branch or a commit.
            let version = if is_full_sha(reference) {
                format!("GC{encoded_ref}")
            } else {
                format!("GB{encoded_ref}")
            };
            format!(
                "{}?path=/{encoded_path}&version={version}&_a=contents",
                base.web_root
            )
        }
    })
}

/// The issue and pull request references of every remote's forge. A number
/// without a repository belongs to the parent project of a fork, so to the
/// remote named `upstream`, or else to the remote commit links use.
pub fn issue_links(remotes: &[Remote], ssh: &SshConfig) -> Vec<IssueLink> {
    let base = |remote: &Remote| parse_remote_url(remote.url.as_deref()?, ssh);
    let own = remotes
        .iter()
        .find(|remote| remote.name == "upstream")
        .and_then(base)
        .or_else(|| web_base(remotes, ssh));
    let mut links = own.as_ref().map(bare_references).unwrap_or_default();
    links.extend(own.iter().flat_map(qualified_references));
    let others = remotes.iter().filter_map(base);
    links.extend(others.flat_map(|base| qualified_references(&base)));
    links
}

/// References by number alone.
fn bare_references(base: &ForgeWebBase) -> Vec<IssueLink> {
    let root = &base.web_root;
    match base.kind {
        ForgeKind::GitHub | ForgeKind::Gitea => {
            vec![IssueLink::new("#", format!("{root}/issues/"))]
        }
        ForgeKind::Generic if serves_other_addresses(base.repository()) => Vec::new(),
        ForgeKind::Generic => vec![IssueLink::new("#", format!("{root}/issues/"))],
        ForgeKind::GitLab => vec![
            IssueLink::new("#", format!("{root}/-/issues/")),
            IssueLink::new("!", format!("{root}/-/merge_requests/")),
        ],
        // Most repositories there keep their issues elsewhere, so a plain
        // `#12` is not Bitbucket's.
        ForgeKind::Bitbucket => vec![IssueLink::new(
            "pull request #",
            format!("{root}/pull-requests/"),
        )],
        ForgeKind::AzureDevOps => {
            let project = root
                .split_once("/_git/")
                .map_or(&**root, |(project, _)| project);
            vec![
                IssueLink::new("Merged PR ", format!("{root}/pullrequest/")),
                IssueLink::new("#", format!("{project}/_workitems/edit/")),
            ]
        }
        ForgeKind::CodeCommit => Vec::new(),
    }
}

/// References that name the repository, such as `owner/repo#12`.
fn qualified_references(base: &ForgeWebBase) -> Vec<IssueLink> {
    let root = &base.web_root;
    let repository = base.repository();
    match base.kind {
        ForgeKind::GitHub | ForgeKind::Gitea => vec![IssueLink::new(
            format!("{repository}#"),
            format!("{root}/issues/"),
        )],
        ForgeKind::Generic if serves_other_addresses(repository) => Vec::new(),
        ForgeKind::Generic => vec![
            IssueLink::new(format!("{repository}#"), format!("{root}/issues/")),
            // Only GitLab writes this, in its merge commits.
            IssueLink::new(
                format!("See merge request {repository}!"),
                format!("{root}/-/merge_requests/"),
            ),
        ],
        ForgeKind::GitLab => vec![
            IssueLink::new(format!("{repository}#"), format!("{root}/-/issues/")),
            IssueLink::new(
                format!("{repository}!"),
                format!("{root}/-/merge_requests/"),
            ),
        ],
        ForgeKind::Bitbucket | ForgeKind::AzureDevOps | ForgeKind::CodeCommit => Vec::new(),
    }
}

/// Whether the path is one of Bitbucket Server or Azure DevOps Server, whose
/// addresses are not GitHub's.
fn serves_other_addresses(repository: &str) -> bool {
    repository.starts_with("scm/") || repository.split('/').any(|part| part == "_git")
}

fn web_base(remotes: &[Remote], ssh: &SshConfig) -> Option<ForgeWebBase> {
    let url = origin_remote(remotes)?.url.as_deref()?;
    parse_remote_url(url, ssh)
}

/// A remote whose URL points at a repository page on a forge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteWebPage {
    pub remote: String,
    pub url: String,
}

impl RemoteWebPage {
    /// The page without its scheme, e.g. `github.com/Auto-Explore/GitComet`.
    pub fn display_address(&self) -> &str {
        self.url
            .split_once("://")
            .map_or(self.url.as_str(), |(_, address)| address)
    }
}

/// The repository page a remote URL points at, e.g.
/// `https://github.com/Auto-Explore/GitComet`.
pub fn remote_web_url(url: &str, ssh: &SshConfig) -> Option<String> {
    parse_remote_url(url, ssh).map(|base| base.web_root)
}

/// Every remote with a web page, `origin` first and the rest in the given
/// order. A page two remotes share (ssh and https of one repo) is listed once,
/// under the first.
pub fn remote_web_pages(remotes: &[Remote], ssh: &SshConfig) -> Vec<RemoteWebPage> {
    let origin_first = remotes
        .iter()
        .filter(|remote| remote.name == "origin")
        .chain(remotes.iter().filter(|remote| remote.name != "origin"));
    let mut pages: Vec<RemoteWebPage> = Vec::new();
    for remote in origin_first {
        let Some(url) = remote
            .url
            .as_deref()
            .and_then(|url| remote_web_url(url, ssh))
        else {
            continue;
        };
        if pages.iter().all(|page| page.url != url) {
            pages.push(RemoteWebPage {
                remote: remote.name.clone(),
                url,
            });
        }
    }
    pages
}

fn parse_remote_url(url: &str, ssh: &SshConfig) -> Option<ForgeWebBase> {
    // A query or fragment never names the repository, and a link built from
    // a URL with control characters or backslashes would reach the browser
    // as something other than what the remote says.
    let url = url.trim().split(['?', '#']).next().unwrap_or_default();
    if url.is_empty()
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return None;
    }

    // scp-like syntax: `git@github.com:owner/repo.git`. A scheme URL like
    // `https://…` also splits on ':' (`https`, `//…`), so only enter this
    // branch when the whole URL has no `://`.
    if !url.contains("://")
        && let Some((user_host, path)) = scp_like(url)
        && !user_host.contains('/')
        && path.contains('/')
    {
        let host_port = user_host.rsplit('@').next()?.trim_start_matches('[');
        let host = host_port
            .split_once(':')
            .map_or(host_port, |(host, _)| host);
        return build_base(&ssh_web_host(host, ssh), None, path, "https");
    }

    // Scheme URLs: https://, http://, git://, ssh:// and git's two aliases for
    // it, git+ssh:// and ssh+git://.
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "https" | "http" | "git" | "ssh" | "git+ssh" | "ssh+git"
    ) {
        return None;
    }
    let (authority, path) = rest.split_once('/')?;
    // Userinfo (`git@`, `user:token@`) only ever precedes the host.
    let host_port = authority.rsplit('@').next()?;
    let (host, port) = host_port
        .split_once(':')
        .map_or((host_port, None), |(host, port)| (host, Some(port)));
    let host = match scheme.as_str() {
        "ssh" | "git+ssh" | "ssh+git" => ssh_web_host(host, ssh),
        _ => Cow::Borrowed(host),
    };
    build_base(&host, web_port(&scheme, port), path, &scheme)
}

/// The host an SSH remote's web links go to. An SSH host can be an alias
/// that `~/.ssh/config` maps to the real host, as with one `Host` per
/// account (`git@github-work:org/repo.git`). A name without a dot can only
/// be such an alias, so it takes the configured host. A name with a dot may
/// be a real web host whose SSH service is configured elsewhere, so it is
/// replaced only by a known forge's host, and never by an IP address.
fn ssh_web_host<'a>(host: &'a str, ssh: &SshConfig) -> Cow<'a, str> {
    let alias = host.trim().to_ascii_lowercase();
    if is_known_forge_host(&alias) {
        return Cow::Borrowed(host);
    }
    let Some(configured) = ssh.host_name(&alias).filter(|name| is_web_host_name(name)) else {
        return Cow::Borrowed(host);
    };
    let alias_is_bare = alias != "localhost" && !alias.contains('.');
    if alias_is_bare || is_known_forge_host(&configured) {
        Cow::Owned(configured)
    } else {
        Cow::Borrowed(host)
    }
}

/// A DNS host name, not an IP address or a value with tokens left in it.
/// A browser reads a name whose last label is a number (`10.0.5`, `0x7f.1`)
/// as an IPv4 address, as the URL standard's "ends in a number" rule says,
/// and no top-level domain is one.
fn is_web_host_name(name: &str) -> bool {
    let ends_in_number = name.rsplit('.').next().is_some_and(|last| {
        let hex = last.strip_prefix("0x").or_else(|| last.strip_prefix("0X"));
        match hex {
            Some(digits) => digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
            None => !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()),
        }
    });
    name.len() <= 253
        && !ends_in_number
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// The port to keep in the web root: an http(s) remote's port is the web
/// server's, while an ssh/git port says nothing about where the web UI is.
fn web_port<'a>(scheme: &str, port: Option<&'a str>) -> Option<&'a str> {
    let port = port.filter(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))?;
    match (scheme, port) {
        ("https", "443") | ("http", "80") => None,
        ("https" | "http", port) => Some(port),
        _ => None,
    }
}

/// The `user@host` and the path of an scp-like remote. Brackets let the form
/// carry a port, around the host or around the user and the host:
/// `git@[host:443]:path` and `[git@host:443]:path` come back as
/// `git@[host:443` and `[git@host:443` with `path`, opening bracket kept.
fn scp_like(url: &str) -> Option<(&str, &str)> {
    match url.split_once("]:") {
        Some((bracketed, path)) if bracketed.contains('[') => Some((bracketed, path)),
        _ => url.split_once(':'),
    }
}

fn build_base(host: &str, port: Option<&str>, path: &str, scheme: &str) -> Option<ForgeWebBase> {
    let host = host.trim().to_ascii_lowercase();
    let path = path.trim();
    if host.is_empty() || (host != "localhost" && !host.contains('.')) {
        return None;
    }
    // A `.` or `..` segment would make the browser open another page than
    // the repository's.
    if repo_path(path).split('/').any(is_dot_segment) {
        return None;
    }
    // Azure DevOps and AWS CodeCommit remotes use a different web-root shape
    // than the GitHub-style `/{owner}/{repo}` layout, so they are handled
    // exclusively here and never fall through to the generic path.
    if is_azure_devops_host(&host) {
        return azure_devops_base(&host, path);
    }
    if is_code_commit_host(&host) {
        return code_commit_base(&host, path);
    }
    let owner_repo = repo_path(path);
    if owner_repo.is_empty() || !owner_repo.contains('/') {
        return None;
    }
    let (kind, host) = public_forge(&host).unwrap_or((ForgeKind::Generic, &host));
    // Keep the remote's own scheme: an http-only self-hosted forge stays
    // reachable over http rather than getting an https URL that may not exist.
    let scheme = if matches!(scheme, "http" | "https") {
        scheme
    } else {
        "https"
    };
    let port = port.map(|port| format!(":{port}")).unwrap_or_default();
    Some(ForgeWebBase {
        kind,
        web_root: format!("{scheme}://{host}{port}/{owner_repo}"),
    })
}

/// The forges with one public host, and the host their pages are on.
/// GitHub, GitLab and Bitbucket each take SSH on a host that serves no
/// pages: one for port 443, and Bitbucket Cloud all of it on
/// `ssh.bitbucket.org`. Their links go to the forge's web host.
fn public_forge(host: &str) -> Option<(ForgeKind, &str)> {
    match host {
        "github.com" | "ssh.github.com" => Some((ForgeKind::GitHub, "github.com")),
        "gitlab.com" | "altssh.gitlab.com" => Some((ForgeKind::GitLab, "gitlab.com")),
        "bitbucket.org" | "ssh.bitbucket.org" | "altssh.bitbucket.org" => {
            Some((ForgeKind::Bitbucket, "bitbucket.org"))
        }
        "codeberg.org" | "gitea.com" | "code.forgejo.org" => Some((ForgeKind::Gitea, host)),
        _ => None,
    }
}

fn is_known_forge_host(host: &str) -> bool {
    public_forge(host).is_some() || is_azure_devops_host(host) || is_code_commit_host(host)
}

fn is_code_commit_host(host: &str) -> bool {
    host.starts_with("git-codecommit.")
}

/// A path segment that the browser resolves as `.` or `..`, percent-encoded
/// or not.
fn is_dot_segment(segment: &str) -> bool {
    matches!(
        crate::url_encoding::decode_utf8(segment).as_ref(),
        "." | ".."
    )
}

/// A remote's repository path without its slashes or `.git` suffix, so
/// `/org/repo.git/` and `org/repo` name the same repository.
fn repo_path(path: &str) -> &str {
    let path = path.trim_matches('/');
    let Some(stem_len) = path.len().checked_sub(".git".len()) else {
        return path;
    };
    match path.get(stem_len..) {
        Some(suffix) if suffix.eq_ignore_ascii_case(".git") => &path[..stem_len],
        _ => path,
    }
}

/// The hosts that host Azure DevOps git repositories: the current
/// `dev.azure.com` (with the SSH-only `ssh.dev.azure.com`) and the legacy
/// `*.visualstudio.com` accounts (with their `vs-ssh.visualstudio.com` SSH
/// host).
fn is_azure_devops_host(host: &str) -> bool {
    host == "dev.azure.com"
        || host == "ssh.dev.azure.com"
        || host == "vs-ssh.visualstudio.com"
        || host.ends_with(".visualstudio.com")
}

/// Web root for an Azure DevOps remote. HTTPS remotes carry the same
/// `/{org}/{project}/_git/{repo}` path as the web UI, while SSH remotes use a
/// `v3/{org}/{project}/{repo}` path and the legacy `*.visualstudio.com` hosts
/// keep the organization in the hostname.
fn azure_devops_base(host: &str, path: &str) -> Option<ForgeWebBase> {
    let parts: Vec<&str> = repo_path(path).split('/').collect();
    let web_root = match (host, parts.as_slice()) {
        ("dev.azure.com", [org, project, "_git", repo]) => {
            format!("https://dev.azure.com/{org}/{project}/_git/{repo}")
        }
        ("ssh.dev.azure.com", ["v3", org, project, repo]) => {
            format!("https://dev.azure.com/{org}/{project}/_git/{repo}")
        }
        ("vs-ssh.visualstudio.com", ["v3", org, project, repo]) => {
            format!("https://{org}.visualstudio.com/{project}/_git/{repo}")
        }
        (legacy_host, [project, "_git", repo]) if legacy_host.ends_with(".visualstudio.com") => {
            format!("https://{legacy_host}/{project}/_git/{repo}")
        }
        _ => return None,
    };
    Some(ForgeWebBase {
        kind: ForgeKind::AzureDevOps,
        web_root,
    })
}

/// Web root for an AWS CodeCommit remote. The git host is
/// `git-codecommit.<region>.amazonaws.com` and the web console lives at
/// `<region>.console.aws.amazon.com/codesuite/codecommit/repositories/<repo>`,
/// which mirrors the remote's `v1/repos/<repo>` path.
fn code_commit_base(host: &str, path: &str) -> Option<ForgeWebBase> {
    let region = host
        .strip_prefix("git-codecommit.")?
        .strip_suffix(".amazonaws.com")?;
    if region.is_empty() || region.contains('.') {
        return None;
    }
    let repo = repo_path(path).strip_prefix("v1/repos/")?;
    if repo.is_empty() || repo.contains('/') {
        return None;
    }
    Some(ForgeWebBase {
        kind: ForgeKind::CodeCommit,
        web_root: format!(
            "https://{region}.console.aws.amazon.com/codesuite/codecommit/repositories/{repo}"
        ),
    })
}

/// Whether a reference is a full 40- or 64-hex-digit git commit id. Forges like
/// Azure DevOps and Gitea need to distinguish branches from commits in the
/// URL (`GB`/`GC`, `src/branch`/`src/commit`).
fn is_full_sha(reference: &str) -> bool {
    matches!(reference.len(), 40 | 64) && reference.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Percent-encode every character outside the RFC 3986 unreserved set (plus
/// `/`, which separates path segments). Backslashes from Windows path
/// rendering are normalized to forward slashes.
fn encode_path(path: &str) -> String {
    let path = if path.contains('\\') {
        std::borrow::Cow::Owned(path.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(path)
    };
    crate::url_encoding::encode_path(path.as_bytes()).collect()
}

#[cfg(test)]
mod tests;
