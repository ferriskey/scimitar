use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, ETAG, HeaderName, LOCATION};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use scimitar_types::ETag;
use serde::Serialize;
use serde_json::Value;

use crate::error::ScimError;

pub const SCIM_MEDIA_TYPE: &str = "application/scim+json";

#[derive(Debug)]
pub(crate) struct Outcome {
    pub(crate) status: StatusCode,
    pub(crate) id: Option<String>,
    pub(crate) body: Option<Value>,
    pub(crate) location: Option<String>,
    pub(crate) version: Option<ETag>,
}

impl Outcome {
    pub(crate) fn no_content() -> Self {
        Self {
            status: StatusCode::NO_CONTENT,
            id: None,
            body: None,
            location: None,
            version: None,
        }
    }

    pub(crate) fn ok(body: &impl Serialize) -> Result<Self, ScimError> {
        Ok(Self {
            status: StatusCode::OK,
            body: Some(serde_json::to_value(body).map_err(|e| ScimError::internal(&e))?),
            ..Self::no_content()
        })
    }
}

impl IntoResponse for Outcome {
    fn into_response(self) -> Response {
        let mut response = match &self.body {
            Some(body) => json(self.status, body),
            None => self.status.into_response(),
        };
        set_header(&mut response, LOCATION, self.location);
        set_header(&mut response, ETAG, self.version.map(|tag| tag.to_string()));
        response
    }
}

impl IntoResponse for ScimError {
    fn into_response(self) -> Response {
        json(self.status(), &self.to_body())
    }
}

fn json(status: StatusCode, body: &impl Serialize) -> Response {
    match serde_json::to_vec(body) {
        Ok(bytes) => {
            let mut response = (status, Body::from(bytes)).into_response();
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(SCIM_MEDIA_TYPE));
            response
        }
        Err(error) => {
            tracing::error!(
                error = &error as &dyn std::error::Error,
                "response not serializable"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn set_header(response: &mut Response, name: HeaderName, value: Option<String>) {
    if let Some(value) = value.and_then(|value| HeaderValue::try_from(value).ok()) {
        response.headers_mut().insert(name, value);
    }
}
