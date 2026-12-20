use super::*;
use gitcomet_core::process::{GitRuntimeState, GitVersion};

const GIT_DOWNLOAD_URL: &str = "https://git-scm.com/downloads";
const GIT_DOWNLOAD_LABEL: &str = "Download Git";

/// The too-old version this process already announced. Every window applies
/// the same runtime change; one notice is enough.
static ANNOUNCED_OUTDATED_GIT: std::sync::Mutex<Option<GitVersion>> = std::sync::Mutex::new(None);

/// The notice for a git older than GitComet supports, if `runtime` is one.
pub(super) fn outdated_git_message(runtime: &GitRuntimeState) -> Option<(GitVersion, String)> {
    let version = runtime
        .version()
        .filter(|version| !version.is_supported())?;
    Some((
        version,
        format!(
            "Git {version} is older than {}, the oldest version {} supports. \
             Some features, such as repository maintenance, are turned off. Please update Git.",
            GitVersion::MINIMUM,
            crate::view::product_name()
        ),
    ))
}

fn claim_outdated_git_notice(version: GitVersion) -> bool {
    let mut announced = ANNOUNCED_OUTDATED_GIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *announced == Some(version) {
        return false;
    }
    *announced = Some(version);
    true
}

#[cfg(test)]
pub(super) fn reset_outdated_git_notice_for_test() {
    *ANNOUNCED_OUTDATED_GIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// The distributions whose old Git this process already announced.
static ANNOUNCED_OUTDATED_WSL_GIT: std::sync::Mutex<
    std::collections::BTreeSet<(String, GitVersion)>,
> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// The notice for each WSL distribution of an open repository whose Git is
/// older than GitComet supports, once per distribution and version.
pub(super) fn outdated_wsl_git_messages(repos: &[RepoState]) -> Vec<String> {
    let locations: Vec<_> = repos
        .iter()
        .filter_map(|repo| gitcomet_core::wsl::routing_location(&repo.spec.workdir))
        .collect();
    if locations.is_empty() {
        return Vec::new();
    }
    let mut announced = ANNOUNCED_OUTDATED_WSL_GIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    gitcomet_core::wsl::outdated_git_versions(&locations)
        .into_iter()
        .filter(|entry| announced.insert(entry.clone()))
        .map(|(distro, version)| {
            format!(
                "Git {version} in the WSL distribution {distro} is older than {}, the oldest version {} supports. \
                 Please update Git in {distro}.",
                GitVersion::MINIMUM,
                crate::view::product_name()
            )
        })
        .collect()
}

impl GitCometView {
    /// Warns once about a Git older than GitComet supports: the configured
    /// one when `runtime_changed`, and that of each WSL distribution with an
    /// open repository.
    pub(super) fn maybe_warn_outdated_git(
        &mut self,
        runtime_changed: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.view_mode != GitCometViewMode::Normal {
            return;
        }
        let mut messages = outdated_wsl_git_messages(&self.state.repos);
        if runtime_changed
            && let Some((version, message)) = outdated_git_message(&self.state.git_runtime)
            && claim_outdated_git_notice(version)
        {
            messages.insert(0, message);
        }
        for message in messages {
            self.push_outdated_git_toast(message, cx);
        }
    }

    fn push_outdated_git_toast(&mut self, message: String, cx: &mut gpui::Context<Self>) {
        self.toast_host.update(cx, |host, cx| {
            host.push_sticky_toast_with_link(
                components::ToastKind::Warning,
                message,
                GIT_DOWNLOAD_URL.to_string(),
                GIT_DOWNLOAD_LABEL.to_string(),
                cx,
            );
        });
    }
}
