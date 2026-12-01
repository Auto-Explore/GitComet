//! The HTTP client installed on the application.
//!
//! `gpui` defaults to [`gpui::http_client::NullHttpClient`], which fails every
//! request, so the startup update check and images a markdown preview points at
//! do nothing until this one is installed. The client itself lives in
//! `gitcomet-http`; this names GitComet to the servers it talks to.

use gpui::http_client::HttpClient;
use std::sync::Arc;

/// The client to install on the application.
pub(crate) fn client() -> Arc<dyn HttpClient> {
    Arc::new(gitcomet_http::Client::new(&user_agent()))
}

fn user_agent() -> String {
    format!(
        "{}/{} ({}; {})",
        gitcomet_core::identity::current().display_name(),
        gitcomet_core::identity::current().version(),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_identifies_the_app_and_platform() {
        let user_agent = user_agent();

        assert!(
            user_agent.starts_with("GitComet/"),
            "servers should be able to attribute the request: {user_agent}"
        );
        assert!(user_agent.contains(std::env::consts::OS));
        assert!(user_agent.contains(std::env::consts::ARCH));
    }
}
