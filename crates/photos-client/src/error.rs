use std::time::Duration;

/// Why a sign-in or token renewal was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("the sign-in expired or was revoked")]
    Rejected,
    #[error("Google asks for a new sign-in in the browser")]
    NeedsBrowser,
    #[error("Google refused the device verification")]
    DeviceRejected,
    #[error("the sign-in token is not valid")]
    InvalidToken,
    #[error("this credential is bound to a device key, which is not supported")]
    TokenBound,
    #[error("the authentication answer was not understood")]
    Unexpected,
}

/// Errors never carry response bodies, tokens or signed URLs.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    #[error("authentication failed: {0}")]
    Auth(#[from] AuthError),
    #[error("the server asked to slow down")]
    RateLimited { retry_after: Option<Duration> },
    #[error("the server answered HTTP {0}")]
    Http(u16),
    #[error("network error: {0}")]
    Network(&'static str),
    #[error("incompatible answer: {0}")]
    Protocol(#[from] photos_protocol::ProtocolError),
    #[error("download address outside Google's download hosts")]
    UntrustedHost,
    #[error("answer larger than the safety limit")]
    TooLarge,
    #[error("could not read the local file")]
    LocalFile,
    #[error("invalid proxy address")]
    InvalidProxy,
    #[error("stopped")]
    Stopped,
}

impl ApiError {
    pub fn is_transient(&self) -> bool {
        match self {
            Self::RateLimited { .. } | Self::Network(_) => true,
            Self::Http(status) => *status >= 500 || *status == 408,
            _ => false,
        }
    }

    pub(crate) fn from_reqwest(error: &reqwest::Error) -> Self {
        Self::Network(if error.is_timeout() {
            "timed out"
        } else if error.is_connect() {
            "could not connect"
        } else {
            "connection interrupted"
        })
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;
