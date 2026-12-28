use domain::StorageMode;
use photos_client::{ApiError, AuthError};
use storage::StorageError;
use transfer_engine::ReserveError;

/// Failure of an operation started by the user.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("the account is not signed in")]
    NotSignedIn,
    #[error("{0}")]
    Refused(&'static str),
}

impl HubError {
    /// Stable code; the interface turns it into a sentence.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Api(error) => api_code(error),
            Self::Storage(StorageError::Vault(_)) => "vault",
            Self::Storage(_) => "local_storage",
            Self::Io(error) => io_code(error),
            Self::NotSignedIn => "sign_in_required",
            Self::Refused(code) => code,
        }
    }
}

pub(crate) fn api_code(error: &ApiError) -> &'static str {
    match error {
        ApiError::Auth(AuthError::Rejected | AuthError::NeedsBrowser) => "sign_in_required",
        ApiError::Auth(AuthError::DeviceRejected) => "device_rejected",
        ApiError::Auth(AuthError::InvalidToken) => "invalid_token",
        ApiError::Auth(AuthError::TokenBound) => "token_bound",
        ApiError::Auth(AuthError::Unexpected) | ApiError::Protocol(_) | ApiError::TooLarge => "incompatible_answer",
        ApiError::RateLimited { .. } => "rate_limited",
        ApiError::Http(404 | 410) => "unavailable",
        ApiError::Http(500..) => "server_error",
        ApiError::Http(_) => "request_refused",
        ApiError::Network(_) => "network",
        ApiError::UntrustedHost => "untrusted_host",
        ApiError::LocalFile => "file_unreadable",
        ApiError::InvalidProxy => "invalid_proxy",
        ApiError::Stopped => "stopped",
    }
}

fn io_code(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "file_missing",
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => "disk_full",
        std::io::ErrorKind::PermissionDenied => "access_denied",
        _ => "file_unreadable",
    }
}

/// How a transfer ended when it did not complete.
#[derive(Debug)]
pub(crate) enum JobError {
    /// Paused, cancelled or shutting down.
    Halted,
    /// Goes back to the queue after a delay.
    Transient(&'static str),
    /// Waits, paused, until the user changes something.
    Blocked(&'static str),
    /// Stopped to protect data or because the outcome is unclear.
    Attention(&'static str),
    Failed(&'static str),
}

impl From<ApiError> for JobError {
    fn from(error: ApiError) -> Self {
        let code = api_code(&error);
        match error {
            ApiError::Stopped => Self::Halted,
            ApiError::Auth(_) => Self::Blocked(code),
            error if error.is_transient() => Self::Transient(code),
            _ => Self::Failed(code),
        }
    }
}

impl From<StorageError> for JobError {
    fn from(error: StorageError) -> Self {
        tracing::error!(%error, "local database");
        Self::Attention("local_storage")
    }
}

impl From<std::io::Error> for JobError {
    fn from(error: std::io::Error) -> Self {
        match io_code(&error) {
            code @ "disk_full" => Self::Blocked(code),
            code => Self::Failed(code),
        }
    }
}

impl From<ReserveError> for JobError {
    fn from(error: ReserveError) -> Self {
        Self::Blocked(match error {
            ReserveError::Oversized => "cache_oversized",
            ReserveError::OutOfSpace => "disk_full",
            ReserveError::UnknownSpace => "disk_unknown",
        })
    }
}

/// Unmetered uploads never fall back to charged ones on their own.
pub(crate) fn check_mode(mode: StorageMode, experimental: bool, suspended: bool) -> Result<(), &'static str> {
    match (mode, experimental, suspended) {
        (StorageMode::OriginalUnmetered, false, _) => Err("experimental_disabled"),
        (StorageMode::OriginalUnmetered, true, true) => Err("unmetered_suspended"),
        _ => Ok(()),
    }
}
