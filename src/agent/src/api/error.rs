//! Errors of the API client.

use reqwest::StatusCode;
use std::error::Error;
use std::fmt;

/// One variant per reaction expected from the agent by the API contract.
#[derive(Debug)]
pub enum ApiError {
    /// 400: sending the same request again would fail the same way.
    BadRequest(String),
    /// 401: token refused or agent revoked.
    Unauthorized,
    /// 413: request body too large.
    TooLarge,
    /// 5xx: server unavailable, retry later.
    Server(StatusCode),
    /// Any status the contract does not define.
    Unexpected(StatusCode),
    /// Success status, but a body that does not follow the contract.
    InvalidResponse,
    /// No response: connection refused, DNS, TLS, timeout...
    Network(reqwest::Error),
}

impl ApiError {
    /// True if the same request may succeed later.
    pub fn is_transient(&self) -> bool {
        matches!(self, ApiError::Server(_) | ApiError::Network(_))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::BadRequest(message) => write!(f, "request refused by the server: {message}"),
            ApiError::Unauthorized => write!(f, "token refused by the server"),
            ApiError::TooLarge => write!(f, "request body too large for the server"),
            ApiError::Server(status) => write!(f, "server unavailable ({status})"),
            ApiError::Unexpected(status) => {
                write!(f, "unexpected response from the server ({status})")
            }
            ApiError::InvalidResponse => write!(f, "invalid response body from the server"),
            ApiError::Network(e) => {
                // reqwest hides the actual cause (e.g. "connection refused") in its sources.
                write!(f, "cannot reach the server: {e}")?;
                let mut source = e.source();
                while let Some(cause) = source {
                    write!(f, ": {cause}")?;
                    source = cause.source();
                }
                Ok(())
            }
        }
    }
}

impl Error for ApiError {}
