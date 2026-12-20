//! Repository Settings' Test connection: can this repository reach its HTTP
//! remote under a proxy policy? Runs as background Git, so it never prompts.

use super::GixRepo;
use crate::util::{
    background::with_background_git, git_workdir_cmd_with_proxy, run_git_background_output_within,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_network::{
    CONNECTION_TEST_BUDGET, ConnectionRoute, ProxyPolicy, ProxyProbeError, RemoteConnectionTest,
    http_remote_for_test, mask_proxy_url, probe_proxy, validate_proxy_url,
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
        let started = Instant::now();
        let deadline = started + CONNECTION_TEST_BUDGET;
        let remotes = self.list_remotes_impl()?;
        let Some(remote) = http_remote_for_test(&remotes) else {
            return Ok(RemoteConnectionTest::NoHttpRemote);
        };
        let name = remote.name.clone();
        if let ProxyPolicy::Custom { url, .. } = policy {
            let endpoint = validate_proxy_url(url)
                .map_err(|error| Error::new(ErrorKind::Backend(error.to_string())))?;
            match probe_proxy(&endpoint, deadline, &|| cancellation.is_cancelled()) {
                Ok(_) => {}
                Err(ProxyProbeError::Cancelled) => cancellation.check_cancelled()?,
                Err(error) => return Ok(RemoteConnectionTest::ProxyUnreachable(error)),
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let output = with_background_git(cancellation, || {
            let mut cmd = git_workdir_cmd_with_proxy(&self.spec.workdir, policy);
            cmd.args(["ls-remote", "--heads", "--"]).arg(&name);
            run_git_background_output_within(cmd, "git ls-remote --heads", remaining, cancellation)
        });
        let detail = match output {
            Ok(output) if output.status.success() => {
                return Ok(RemoteConnectionTest::Reached {
                    remote: name,
                    route: ConnectionRoute::of(policy),
                    elapsed: started.elapsed(),
                });
            }
            Ok(output) => last_line(&bytes_to_text_preserving_utf8(&output.stderr)),
            Err(error) => {
                cancellation.check_cancelled()?;
                last_line(&error.to_string())
            }
        };
        Ok(RemoteConnectionTest::RemoteFailed {
            remote: name,
            detail: mask_proxy_url(&detail),
        })
    }
}

/// Git's last message line names the cause, such as `Could not resolve proxy`.
fn last_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("Git failed without a message");
    line.strip_prefix("fatal: ").unwrap_or(line).to_owned()
}
