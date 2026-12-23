use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use reqwest::StatusCode;
use scimitar_types::ScimType;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error("no bearer token could be obtained")]
    Token(#[source] Box<dyn StdError + Send + Sync>),
    #[error("the SCIM service could not be reached or did not answer")]
    Transport(#[source] reqwest::Error),
    #[error(transparent)]
    Service(ServiceError),
    #[error("`{0}` cannot be used as a resource id")]
    InvalidId(String),
    #[error("the request cannot be written as JSON")]
    Encode(#[source] serde_json::Error),
    #[error(transparent)]
    Decode(DecodeError),
    #[error("the response is larger than {0} bytes")]
    ResponseTooLarge(usize),
    #[error("the service created a resource without giving its id")]
    MissingId,
    #[error("the service answered the page starting at {received} instead of {requested}")]
    WrongPage { requested: usize, received: usize },
}

#[derive(Error)]
#[error("the response is not the expected SCIM message")]
pub struct DecodeError(serde_json::Error);

impl DecodeError {
    pub fn cause(&self) -> &serde_json::Error {
        &self.0
    }
}

impl fmt::Debug for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DecodeError")
            .field(&self.0.classify())
            .finish()
    }
}

impl Error {
    pub(crate) fn decode(error: serde_json::Error) -> Self {
        Self::Decode(DecodeError(error))
    }

    pub(crate) fn transport(error: reqwest::Error) -> Self {
        Self::Transport(error.without_url())
    }

    pub fn service(&self) -> Option<&ServiceError> {
        match self {
            Self::Service(error) => Some(error),
            _ => None,
        }
    }

    pub fn status(&self) -> Option<StatusCode> {
        self.service().map(|error| error.status)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServiceError {
    pub status: StatusCode,
    pub scim_type: Option<ScimType>,
    pub detail: Option<String>,
    pub retry_after: Option<Duration>,
}

impl ServiceError {
    pub(crate) fn parse(status: StatusCode, retry_after: Option<Duration>, body: &[u8]) -> Self {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        Self {
            status,
            scim_type: body
                .get("scimType")
                .and_then(|scim_type| ScimType::deserialize(scim_type).ok()),
            detail: body
                .get("detail")
                .and_then(Value::as_str)
                .map(str::to_owned),
            retry_after,
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the SCIM service answered {}", self.status)?;
        match &self.detail {
            Some(detail) => write!(f, ": {detail}"),
            None => Ok(()),
        }
    }
}

impl StdError for ServiceError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_body_is_read_as_far_as_possible() {
        let parse = |body: &str| ServiceError::parse(StatusCode::CONFLICT, None, body.as_bytes());

        let error = parse(r#"{"status": 409, "scimType": "uniqueness", "detail": "taken"}"#);
        assert_eq!(error.scim_type, Some(ScimType::Uniqueness));
        assert_eq!(
            error.to_string(),
            "the SCIM service answered 409 Conflict: taken"
        );

        let error = parse(r#"{"scimType": "vendorSpecific", "detail": "taken"}"#);
        assert_eq!(error.scim_type, None);
        assert_eq!(error.detail.as_deref(), Some("taken"));

        for body in ["", "<html>", "[]", r#"{"detail": 1}"#] {
            assert_eq!(parse(body).detail, None, "{body}");
        }
    }
}
