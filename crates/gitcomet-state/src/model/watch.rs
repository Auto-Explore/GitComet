use crate::msg::{RepoWatchDegradedReason, WatchWarning};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WatchDisabledReason {
    WslShare,
    NativeUnavailable,
}

impl WatchDisabledReason {
    pub(crate) fn for_path(path: &Path) -> Option<Self> {
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if let Some(Component::Prefix(prefix)) = path.components().next()
                && let Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) = prefix.kind()
                && (server.eq_ignore_ascii_case("wsl.localhost")
                    || server.eq_ignore_ascii_case("wsl$"))
            {
                return Some(Self::WslShare);
            }
        }
        #[cfg(not(windows))]
        let _ = path;
        None
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum RepoWatchCoverage {
    #[default]
    Unknown,
    Full,
    Partial(RepoWatchDegradedReason),
    Disabled(WatchDisabledReason),
}

impl RepoWatchCoverage {
    /// The warning shown on entering this coverage from `previous`. A disabled
    /// watcher warns only on a linked worktree: the main checkout's header
    /// shows it.
    pub(crate) fn warning_since(self, previous: Self, linked: bool) -> Option<WatchWarning> {
        match self {
            Self::Partial(reason) if !matches!(previous, Self::Partial(_)) => {
                Some(WatchWarning::Partial(reason))
            }
            Self::Disabled(WatchDisabledReason::NativeUnavailable)
                if linked && previous != self =>
            {
                Some(WatchWarning::LinkedUnavailable)
            }
            _ => None,
        }
    }

    pub(crate) fn for_path(path: &Path) -> Self {
        WatchDisabledReason::for_path(path).map_or(Self::Unknown, Self::Disabled)
    }

    pub fn disabled_reason(self) -> Option<WatchDisabledReason> {
        match self {
            Self::Disabled(reason) => Some(reason),
            Self::Unknown | Self::Full | Self::Partial(_) => None,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_wsl_unc_servers_disable_native_watching() {
        for path in [
            r"\\wsl$\Ubuntu\home\repo",
            r"\\WsL.LoCaLhOsT\Debian\repo",
            r"\\?\UNC\WSL$\Ubuntu\repo",
            r"\\?\UNC\wsl.localhost\Ubuntu\repo",
        ] {
            assert_eq!(
                RepoWatchCoverage::for_path(Path::new(path)),
                RepoWatchCoverage::Disabled(WatchDisabledReason::WslShare),
                "{path}"
            );
        }
        for path in [
            r"C:\wsl.localhost\repo",
            r"\\nas\wsl$\repo",
            r"\\wsl.localhost.example\share\repo",
            r"\\?\UNC\nas\share\repo",
        ] {
            assert_eq!(
                RepoWatchCoverage::for_path(Path::new(path)),
                RepoWatchCoverage::Unknown,
                "{path}"
            );
        }
    }
}
