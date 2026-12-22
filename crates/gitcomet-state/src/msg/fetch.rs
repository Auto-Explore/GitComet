use crate::model::RepoId;

/// Fetch operations share authentication, cancellation, and transfer reporting.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum FetchMsg {
    All {
        repo_id: RepoId,
    },
    /// Fetches every remote and drops the remote branches they no longer
    /// have, whatever the setting for ordinary fetches says.
    AllAndPrune {
        repo_id: RepoId,
    },
    Remote {
        repo_id: RepoId,
        remote: String,
    },
    Refspecs {
        repo_id: RepoId,
        remote: String,
        refspecs: Vec<String>,
    },
}
