//! Repository Settings' Test connection: can this repository reach its HTTP
//! remote under a proxy policy? Runs as background Git, so it never prompts.

use super::GixRepo;
use crate::util::{
    background::with_background_git, git_workdir_cmd_with_proxy, run_git_background_output_within,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_network::{
    CONNECTION_TEST_BUDGET, ConnectionRoute, PROXY_CONNECT_TIMEOUT, ProxyPolicy, ProxyProbeError,
    RemoteConnectionTest, http_remote_for_test, mask_proxy_url, probe_proxy, validate_proxy_url,
};
use gitcomet_core::process::bytes_to_text_preserving_utf8;
use gitcomet_core::services::{CancellationToken, Result};
use std::time::Instant;

impl GixRepo {
    pub(super) fn test_remote_connection_impl(
        &self,
        policy: &ProxyPolicy,
        cancellation: &CancellationToken,
    ) -> Result<RemoteConnectionTest> {
        let endpoint = policy
            .url()
            .map(validate_proxy_url)
            .transpose()
            .map_err(|error| Error::new(ErrorKind::Backend(error.to_string())))?;
        let remotes = self.list_remotes_impl()?;
        let Some(remote) = http_remote_for_test(&remotes) else {
            return Ok(RemoteConnectionTest::NoHttpRemote);
        };
        let name = remote.name.clone();
        let route = if self.git_names_a_proxy_for(&name)? {
            ConnectionRoute::System
        } else {
            ConnectionRoute::for_remote(remote.url.as_deref().unwrap_or_default(), policy)
        };
        let started = Instant::now();
        let output = with_background_git(cancellation, || {
            let mut cmd = git_workdir_cmd_with_proxy(&self.spec.workdir, policy);
            cmd.args(["ls-remote", "--heads", "--"]).arg(&name);
            run_git_background_output_within(
                cmd,
                "git ls-remote --heads",
                CONNECTION_TEST_BUDGET,
                cancellation,
            )
        });
        let detail = match output {
            Ok(output) if output.status.success() => {
                return Ok(RemoteConnectionTest::Reached {
                    remote: name,
                    route,
                    elapsed: started.elapsed(),
                });
            }
            Ok(output) => cause(&bytes_to_text_preserving_utf8(&output.stderr)),
            Err(error) => {
                cancellation.check_cancelled()?;
                cause(&error.to_string())
            }
        };
        // Git needed the proxy only on this route: is that what failed?
        if let (ConnectionRoute::Proxy, Some(endpoint)) = (route, endpoint) {
            let deadline = Instant::now() + PROXY_CONNECT_TIMEOUT;
            match probe_proxy(&endpoint, deadline, &|| cancellation.is_cancelled()) {
                Ok(_) => {}
                Err(ProxyProbeError::Cancelled) => cancellation.check_cancelled()?,
                Err(error) => return Ok(RemoteConnectionTest::ProxyUnreachable(error)),
            }
        }
        Ok(RemoteConnectionTest::RemoteFailed {
            remote: name,
            detail: mask_proxy_url(&detail),
        })
    }

    /// Whether Git's configuration has a proxy for this remote or for some
    /// URLs. Git prefers both to the policy.
    fn git_names_a_proxy_for(&self, remote: &str) -> Result<bool> {
        let repo = self.reopen_repo()?;
        let snapshot = repo.config_snapshot();
        let config = snapshot.plumbing();
        Ok(config
            .string(format!("remote.{remote}.proxy").as_str())
            .is_some()
            || config
                .sections_by_name("http")
                .into_iter()
                .flatten()
                .any(|section| {
                    section.header().subsection_name().is_some() && section.value("proxy").is_some()
                }))
    }
}

/// Git's last `fatal:` line names the cause, such as `Could not resolve proxy`.
/// After it can come what an extension says about a login it provides.
fn cause(text: &str) -> String {
    let lines = || text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines()
        .filter_map(|line| line.strip_prefix("fatal: "))
        .next_back()
        .or_else(|| lines().next_back())
        .unwrap_or("Git failed without a message")
        .to_owned()
}
