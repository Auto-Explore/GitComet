//! The facts an open Git Flow dialog plans from, and the fetch before them.

use gitcomet_base::Loadable;
use gitcomet_core::git_flow::facts::{FactsRequest, FlowFacts};
use gitcomet_core::git_flow::plan::FlowFetch;
use gitcomet_core::git_flow::preflight::{FlowCheck, FlowPrediction};
use gitcomet_core::services::CancellationToken;
use std::sync::Arc;

/// Where the dialog's fetch stands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FlowFetchState {
    /// Off for this command, or there is no remote.
    Skipped,
    CheckingRemote(FlowFetch),
    Running(FlowFetch),
    Succeeded,
    /// The facts come from the remote-tracking refs as they were.
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitFlowFacts {
    pub request: FactsRequest,
    pub fetch: FlowFetchState,
    pub facts: Loadable<Arc<FlowFacts>>,
}

#[derive(Clone, Debug, Default)]
pub enum FlowPreflight {
    Refreshing {
        cancellation: CancellationToken,
    },
    #[default]
    Idle,
    Checking {
        checks: Arc<[FlowCheck]>,
        cancellation: CancellationToken,
    },
    Ready {
        checks: Arc<[FlowCheck]>,
        result: Result<Arc<[FlowPrediction]>, String>,
    },
}
