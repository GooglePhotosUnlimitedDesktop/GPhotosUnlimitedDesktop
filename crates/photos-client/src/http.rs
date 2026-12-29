use crate::{ApiError, Result};
use bytes::{Bytes, BytesMut};
use photos_protocol::endpoints;
use rand::Rng;
use reqwest::{Client, Response, StatusCode, header};
use std::sync::Arc;
use std::time::Duration;

/// Hosts to talk to. Everything except tests uses [`Endpoints::default`].
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub auth: String,
    pub setup_auth: String,
    pub data: String,
    pub upload: String,
    pub thumbnails: String,
    any_download_host: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            auth: endpoints::AUTH_HOST.into(),
            setup_auth: endpoints::SETUP_AUTH_HOST.into(),
            data: endpoints::DATA_HOST.into(),
            upload: endpoints::UPLOAD_HOST.into(),
            thumbnails: endpoints::THUMBNAIL_HOST.into(),
            any_download_host: false,
        }
    }
}

impl Endpoints {
    /// Sends everything to one local server. For tests only: this also turns
    /// off the download host check.
    pub fn single_host(base: &str) -> Self {
        let base = base.trim_end_matches('/').to_owned();
        Self {
            auth: base.clone(),
            setup_auth: base.clone(),
            data: base.clone(),
            upload: base.clone(),
            thumbnails: base,
            any_download_host: true,
        }
    }

    pub(crate) fn check_download(&self, url: &url::Url) -> Result<()> {
        let trusted = url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port_or_known_default() == Some(443)
            && url.host_str().is_some_and(endpoints::is_download_host);
        if trusted || self.any_download_host { Ok(()) } else { Err(ApiError::UntrustedHost) }
    }
}

/// Something the transfer engine should react to while a call is retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    RateLimited,
    ServerError,
    NetworkError,
}

pub type SignalHandler = Arc<dyn Fn(Signal) + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { attempts: 5, base_delay: Duration::from_secs(1), max_delay: Duration::from_secs(60) }
    }
}

impl RetryPolicy {
    /// Exponential delay with full jitter over its upper half. A delay asked
    /// for by the server is a minimum.
    pub fn delay(&self, attempt: u32, error: &ApiError) -> Duration {
        let ceiling = self.base_delay.saturating_mul(1 << attempt.min(16)).min(self.max_delay);
        let jittered = ceiling.mul_f64(rand::rng().random_range(0.5..=1.0));
        match error {
            ApiError::RateLimited { retry_after: Some(asked) } => jittered.max(*asked),
            _ => jittered,
        }
    }
}

#[derive(Clone)]
pub struct HttpOptions {
    pub endpoints: Endpoints,
    pub proxy: Option<String>,
    pub request_timeout: Duration,
    /// How long a connection may move nothing before it counts as lost.
    pub quiet: Duration,
    /// Downloads of at least this many bytes use several connections.
    pub split_from: u64,
    pub retry: RetryPolicy,
    pub on_signal: Option<SignalHandler>,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            endpoints: Endpoints::default(),
            proxy: None,
            request_timeout: Duration::from_secs(60),
            quiet: Duration::from_secs(120),
            split_from: 64 << 20,
            retry: RetryPolicy::default(),
            on_signal: None,
        }
    }
}

impl HttpOptions {
    /// TLS is always verified, also through a proxy, and redirects are never
    /// followed on their own: a token must not travel to another host.
    pub(crate) fn client(&self) -> Result<Client> {
        self.build(Client::builder().read_timeout(self.quiet))
    }

    /// For whole files. Over HTTP/2 every file of the account would share one
    /// connection, and the server allows 1 MiB on its way there: some 5 MB/s
    /// for all of them together at 200 ms. Here each has a connection.
    pub(crate) fn download_client(&self) -> Result<Client> {
        self.build(Client::builder().http1_only().read_timeout(self.quiet))
    }

    /// Without `read_timeout`: it runs from the first byte sent until the
    /// answer, so it would cut every upload longer than that, however well it
    /// goes. The upload watches its own progress instead.
    pub(crate) fn upload_client(&self) -> Result<Client> {
        self.build(Client::builder().http1_only().tcp_nodelay(true))
    }

    fn build(&self, builder: reqwest::ClientBuilder) -> Result<Client> {
        let mut builder = builder
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30));
        if let Some(proxy) = self.proxy.as_deref().filter(|p| !p.trim().is_empty()) {
            builder = builder.proxy(reqwest::Proxy::all(proxy.trim()).map_err(|_| ApiError::InvalidProxy)?);
        }
        builder.build().map_err(|error| ApiError::from_reqwest(&error))
    }

    pub(crate) fn signal(&self, error: &ApiError) {
        let signal = match error {
            ApiError::RateLimited { .. } => Signal::RateLimited,
            ApiError::Http(500..) => Signal::ServerError,
            ApiError::Network(_) => Signal::NetworkError,
            _ => return,
        };
        if let Some(handler) = &self.on_signal {
            handler(signal);
        }
    }
}

/// Library pages of large accounts run to many megabytes; this only stops a
/// runaway answer.
pub(crate) const MAX_RESPONSE: usize = 256 << 20;

pub(crate) fn check_status(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        let retry_after = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok()?.trim().parse().ok())
            .map(|seconds: u64| Duration::from_secs(seconds.min(3600)));
        return Err(ApiError::RateLimited { retry_after });
    }
    Err(ApiError::Http(status.as_u16()))
}

pub(crate) async fn read_limited(mut response: Response, limit: usize) -> Result<Bytes> {
    let mut body = BytesMut::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| ApiError::from_reqwest(&error))? {
        if body.len() + chunk.len() > limit {
            return Err(ApiError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body.freeze())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_grow_stay_bounded_and_respect_the_server() {
        let policy = RetryPolicy::default();
        let network = ApiError::Network("x");
        for attempt in 0..40 {
            let delay = policy.delay(attempt, &network);
            assert!(delay >= Duration::from_millis(500) && delay <= policy.max_delay);
        }
        let asked = ApiError::RateLimited { retry_after: Some(Duration::from_secs(300)) };
        assert_eq!(policy.delay(0, &asked), Duration::from_secs(300));
    }

    #[test]
    fn download_addresses_are_checked() {
        let endpoints = Endpoints::default();
        let check = |text: &str| endpoints.check_download(&url::Url::parse(text).unwrap());
        assert_eq!(check("https://lh3.googleusercontent.com/x"), Ok(()));
        for bad in [
            "http://lh3.googleusercontent.com/x",
            "https://user@lh3.googleusercontent.com/x",
            "https://lh3.googleusercontent.com:8443/x",
            "https://example.com/x",
        ] {
            assert_eq!(check(bad), Err(ApiError::UntrustedHost), "{bad}");
        }
    }
}
