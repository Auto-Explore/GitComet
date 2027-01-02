//! The application's HTTP client: reqwest on a tokio runtime of its own.
//!
//! GPUI's default client fails every request, so the update check and images a
//! markdown preview points at do nothing until this one is installed. reqwest
//! brings system proxy settings, the OS trust store and IPv4/IPv6 fallback.
//! Its futures need tokio, so, as in Zed, each request runs on this crate's
//! one-thread runtime beside GPUI's executor and is aborted when its caller
//! drops it. No other GitComet crate is a dependency, so downstream products
//! can share the runtime and the client.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use futures::AsyncReadExt as _;
use futures::future::BoxFuture;
use gpui::http_client::{AsyncBody, HttpClient, RedirectPolicy, Request, RequestTimeout, Response};
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderValue, LOCATION};
use reqwest::{Method, StatusCode};
use url::Url;

/// How long a whole request may take, redirects and body included, unless it
/// names a time of its own.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Ceiling on a response body.
///
/// Requests are driven by repository content — a markdown file names the URLs —
/// so a hostile or broken server must not be able to stream unbounded data into
/// memory.
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Redirects to follow before giving up, for a request that sets no lower limit.
const MAX_REDIRECTS: u32 = 5;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// The runtime every request runs on, started on first use.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            // GPUI has its own executor; network waits need one thread.
            .worker_threads(1)
            .thread_name("http-client")
            .enable_all()
            .build()
            .expect("the HTTP runtime's worker thread could not be started")
    })
}

/// A GPUI HTTP client backed by reqwest.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    /// `None` when the name given is not a legal header value.
    user_agent: Option<HeaderValue>,
    /// Built on the first request, on the runtime: building it loads the
    /// system's CA certificates, which must not slow or fail app launch.
    client: tokio::sync::OnceCell<reqwest::Client>,
}

impl Client {
    pub fn new(user_agent: &str) -> Self {
        Self {
            inner: Arc::new(Inner {
                user_agent: HeaderValue::from_str(user_agent).ok(),
                client: tokio::sync::OnceCell::new(),
            }),
        }
    }
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        self.inner.user_agent.as_ref()
    }

    /// reqwest reads the system's proxy settings itself, for each URL.
    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let inner = self.inner.clone();
        let timeout = request
            .extensions()
            .get::<RequestTimeout>()
            .map_or(REQUEST_TIMEOUT, |timeout| timeout.0);
        let task = runtime().spawn(async move {
            let url = request.uri().to_string();
            match tokio::time::timeout(timeout, inner.fetch(request)).await {
                Ok(result) => result,
                Err(_) => Err(anyhow!(
                    "request timed out after {} seconds: {url}",
                    timeout.as_secs()
                )),
            }
        });
        let abort = AbortOnDrop(task.abort_handle());

        Box::pin(async move {
            let _abort = abort;
            task.await?
        })
    }
}

/// Cancels the request when the caller stops waiting for it.
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Inner {
    async fn client(&self) -> reqwest::Result<&reqwest::Client> {
        self.client
            .get_or_try_init(|| async {
                let mut client = reqwest::Client::builder()
                    // reqwest sets redirects per client; `fetch` follows them
                    // itself so each request can choose.
                    .redirect(reqwest::redirect::Policy::none());
                if let Some(user_agent) = &self.user_agent {
                    client = client.user_agent(user_agent.clone());
                }
                client.build()
            })
            .await
    }

    async fn fetch(&self, request: Request<AsyncBody>) -> anyhow::Result<Response<AsyncBody>> {
        let client = self.client().await?;
        let (mut parts, mut body) = request.into_parts();
        let uri = parts.uri.to_string();
        let mut url = Url::parse(&uri).with_context(|| format!("invalid URL: {uri}"))?;
        // A page that moved is fetched from where it went. A request that sends
        // something is not repeated somewhere its caller did not name.
        let max_redirects = match parts.extensions.get::<RedirectPolicy>() {
            _ if !matches!(parts.method, Method::GET | Method::HEAD) => None,
            Some(RedirectPolicy::FollowAll) => Some(MAX_REDIRECTS),
            Some(RedirectPolicy::FollowLimit(limit)) => Some(MAX_REDIRECTS.min(*limit)),
            Some(RedirectPolicy::NoFollow) | None => None,
        };
        let mut sent = Vec::new();
        body.read_to_end(&mut sent).await?;

        let mut redirects = 0;
        loop {
            let response = client
                .request(parts.method.clone(), url.clone())
                .headers(parts.headers.clone())
                .body(sent.clone())
                .send()
                .await?;
            if let Some(max_redirects) = max_redirects
                && let Some(next) = redirect_target(&url, &response)?
            {
                if redirects == max_redirects {
                    bail!("more than {max_redirects} redirects: {url}");
                }
                if next.origin() != url.origin() {
                    parts.headers.remove(AUTHORIZATION);
                    parts.headers.remove(COOKIE);
                }
                redirects += 1;
                url = next;
                continue;
            }

            let mut answer = Response::new(AsyncBody::empty());
            *answer.status_mut() = response.status();
            *answer.headers_mut() = response.headers().clone();
            *answer.body_mut() = read_body_within_limit(response, MAX_RESPONSE_BYTES)
                .await?
                .into();
            return Ok(answer);
        }
    }
}

/// Where a redirect response points, resolved against the URL that returned
/// it, or `None` when the response is not one to follow.
fn redirect_target(current: &Url, response: &reqwest::Response) -> anyhow::Result<Option<Url>> {
    let is_redirect = matches!(
        response.status(),
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    );
    if !is_redirect {
        return Ok(None);
    }
    let Some(location) = response.headers().get(LOCATION) else {
        return Ok(None);
    };

    let location = location
        .to_str()
        .with_context(|| format!("redirect location is not text: {current}"))?;
    let next = current
        .join(location)
        .with_context(|| format!("invalid redirect location {location:?}: {current}"))?;
    if !matches!(next.scheme(), "http" | "https") {
        bail!("redirect to a non-HTTP URL {next}: {current}");
    }
    Ok(Some(next))
}

/// Read a whole body, or fail if it is larger than `limit`.
///
/// Returning the truncated bytes with a success status would hand a decoder a
/// corrupt file and let it report the wrong reason.
async fn read_body_within_limit(
    mut response: reqwest::Response,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > limit {
            bail!(
                "response body exceeds the {limit} byte limit: {}",
                response.url()
            );
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ceiling is the only thing these tests are about, so they drive the
    /// bounded read directly at a small limit rather than pushing 16 MiB
    /// through a real socket for a boundary check.
    const TEST_LIMIT: usize = 8;

    fn response_with_body(len: usize) -> reqwest::Response {
        http::Response::new(vec![b'x'; len]).into()
    }

    #[test]
    fn a_body_at_the_ceiling_is_returned_whole() {
        // The ceiling itself is not too big: an off-by-one here would reject
        // every response of exactly the limit.
        let read = runtime()
            .block_on(read_body_within_limit(
                response_with_body(TEST_LIMIT),
                TEST_LIMIT,
            ))
            .expect("a body at the limit is fine");

        assert_eq!(read.len(), TEST_LIMIT);
    }

    #[test]
    fn a_body_over_the_ceiling_fails_instead_of_truncating() {
        let Err(error) = runtime().block_on(read_body_within_limit(
            response_with_body(TEST_LIMIT + 1),
            TEST_LIMIT,
        )) else {
            panic!("a body past the limit must surface as an error");
        };

        assert!(
            error.to_string().contains("limit"),
            "the error should say what went wrong: {error}"
        );
    }
}
