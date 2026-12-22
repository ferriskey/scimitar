use std::error::Error as StdError;

use axum::http::StatusCode;
use scimitar_filter::{EvaluationError, ParseError};
use scimitar_types::{ErrorResponse, ScimType};
use thiserror::Error;
use tracing::error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ProviderError {
    #[error("resource not found")]
    NotFound,
    #[error("{0}")]
    Uniqueness(String),
    #[error("the resource has changed on the server")]
    PreconditionFailed,
    #[error("{0}")]
    Mutability(String),
    #[error("{0}")]
    NoTarget(String),
    #[error("{0}")]
    InvalidValue(String),
    #[error("{0}")]
    InvalidFilter(String),
    #[error("{0}")]
    TooMany(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    NotImplemented(String),
    #[error("internal provider error")]
    Internal(#[source] Box<dyn StdError + Send + Sync>),
}

impl ProviderError {
    pub fn internal(source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self::Internal(source.into())
    }
}

impl From<EvaluationError> for ProviderError {
    fn from(error: EvaluationError) -> Self {
        Self::InvalidFilter(error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{status}: {detail}")]
pub struct ScimError {
    status: StatusCode,
    scim_type: Option<ScimType>,
    detail: String,
}

impl ScimError {
    pub fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            status,
            scim_type: None,
            detail: detail.into(),
        }
    }

    pub fn bad_request(scim_type: ScimType, detail: impl Into<String>) -> Self {
        Self {
            scim_type: Some(scim_type),
            ..Self::new(StatusCode::BAD_REQUEST, detail)
        }
    }

    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, detail)
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn scim_type(&self) -> Option<ScimType> {
        self.scim_type
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn to_body(&self) -> ErrorResponse {
        ErrorResponse::new(self.status.as_u16(), self.scim_type, self.detail.clone())
    }

    pub(crate) fn internal(source: &(dyn StdError + 'static)) -> Self {
        error!(error = source, "scim request failed");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
    }

    pub(crate) fn syntax(detail: impl Into<String>) -> Self {
        Self::bad_request(ScimType::InvalidSyntax, detail)
    }

    pub(crate) fn value(detail: impl Into<String>) -> Self {
        Self::bad_request(ScimType::InvalidValue, detail)
    }

    pub(crate) fn filter(detail: impl Into<String>) -> Self {
        Self::bad_request(ScimType::InvalidFilter, detail)
    }

    pub(crate) fn path(detail: impl Into<String>) -> Self {
        Self::bad_request(ScimType::InvalidPath, detail)
    }

    pub(crate) fn mutability(detail: impl Into<String>) -> Self {
        Self::bad_request(ScimType::Mutability, detail)
    }

    pub(crate) fn too_large(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, detail)
    }

    pub(crate) fn invalid_filter(error: &ParseError) -> Self {
        Self::filter(format!("Invalid filter: {error}"))
    }

    pub(crate) fn resource_not_found(id: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("Resource {id} not found"))
    }

    pub(crate) fn from_provider(error: ProviderError, id: Option<&str>) -> Self {
        let bad_request = |scim_type, detail| Self::bad_request(scim_type, detail);
        match error {
            ProviderError::NotFound => match id {
                Some(id) => Self::resource_not_found(id),
                None => Self::new(StatusCode::NOT_FOUND, "Resource not found"),
            },
            ProviderError::Uniqueness(detail) => Self {
                scim_type: Some(ScimType::Uniqueness),
                ..Self::new(StatusCode::CONFLICT, detail)
            },
            ProviderError::PreconditionFailed => Self::new(
                StatusCode::PRECONDITION_FAILED,
                "Failed to update. Resource changed on the server.",
            ),
            ProviderError::Mutability(detail) => bad_request(ScimType::Mutability, detail),
            ProviderError::NoTarget(detail) => bad_request(ScimType::NoTarget, detail),
            ProviderError::InvalidValue(detail) => bad_request(ScimType::InvalidValue, detail),
            ProviderError::InvalidFilter(detail) => bad_request(ScimType::InvalidFilter, detail),
            ProviderError::TooMany(detail) => bad_request(ScimType::TooMany, detail),
            ProviderError::TooLarge(detail) => Self::too_large(detail),
            ProviderError::Forbidden(detail) => Self::new(StatusCode::FORBIDDEN, detail),
            ProviderError::NotImplemented(detail) => Self::new(StatusCode::NOT_IMPLEMENTED, detail),
            ProviderError::Internal(source) => Self::internal(source.as_ref()),
        }
    }
}
