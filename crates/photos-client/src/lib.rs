//! Client for the unofficial Google Photos mobile protocol.
//!
//! [`PhotosApi`] is the seam the rest of the application depends on, so the
//! protocol can be replaced and tests can run against a fake.

mod api;
mod auth;
mod error;
mod google;
mod http;
mod parts;

pub use api::{ByteGate, CommitUpload, Download, NoGate, PhotosApi, Stopped};
pub use auth::{Credential, exchange_setup_token};
pub use error::{ApiError, AuthError, Result};
pub use google::GooglePhotos;
pub use http::{Endpoints, HttpOptions, RetryPolicy, Signal, SignalHandler};
