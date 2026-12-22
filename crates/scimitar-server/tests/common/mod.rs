#![allow(
    dead_code,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::{Extension, Router};
use http_body_util::BodyExt;
use scimitar_server::{InMemoryProvider, RequestContext, ServerConfig, Tenant, router};
use scimitar_types::urn;
use serde_json::{Value, json};
use tower::ServiceExt;

pub(crate) const BASE: &str = "https://example.com/v2";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Acme(pub(crate) &'static str);

impl Tenant for Acme {
    type Principal = String;
}

pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Value,
}

impl Reply {
    pub(crate) fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("no header {name}"))
            .to_str()
            .unwrap()
    }

    #[track_caller]
    pub(crate) fn expect(self, status: u16) -> Self {
        assert_eq!(self.status.as_u16(), status, "{}", self.body);
        self
    }

    #[track_caller]
    pub(crate) fn expect_error(self, status: u16, scim_type: Option<&str>) -> Self {
        let reply = self.expect(status);
        assert_eq!(reply.header("content-type"), "application/scim+json");
        assert_eq!(reply.body["schemas"], json!([urn::ERROR]));
        assert_eq!(reply.body["status"], status.to_string());
        assert_eq!(reply.body["scimType"].as_str(), scim_type, "{}", reply.body);
        assert!(!reply.body["detail"].as_str().unwrap().is_empty());
        reply
    }

    pub(crate) fn id(&self) -> String {
        self.body["id"].as_str().unwrap().to_owned()
    }
}

#[derive(Clone)]
pub(crate) struct Api {
    router: Router,
}

impl Api {
    pub(crate) fn new() -> Self {
        Self::with_config(ServerConfig::new(BASE))
    }

    pub(crate) fn with_config(config: ServerConfig) -> Self {
        Self {
            router: router(InMemoryProvider::<Acme>::default(), config),
        }
    }

    pub(crate) fn unauthenticated(router: Router) -> Self {
        Self { router }
    }

    pub(crate) fn router(&self) -> Router {
        self.router.clone()
    }

    pub(crate) fn tenant(&self, name: &'static str) -> Self {
        let context = RequestContext::new(Acme(name), "provisioner".to_owned());
        Self {
            router: self.router.clone().layer(Extension(context)),
        }
    }

    pub(crate) async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    pub(crate) async fn call(
        &self,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> Reply {
        let mut request = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/scim+json; charset=utf-8");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.send(request.body(body).unwrap()).await
    }

    pub(crate) async fn get(&self, uri: &str) -> Reply {
        self.call(Method::GET, uri, &[], None).await
    }

    pub(crate) async fn post(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::POST, uri, &[], Some(body)).await
    }

    pub(crate) async fn put(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::PUT, uri, &[], Some(body)).await
    }

    pub(crate) async fn patch(&self, uri: &str, operations: Value) -> Reply {
        let body = json!({"schemas": [urn::PATCH_OP], "Operations": operations});
        self.call(Method::PATCH, uri, &[], Some(body)).await
    }

    pub(crate) async fn delete(&self, uri: &str) -> Reply {
        self.call(Method::DELETE, uri, &[], None).await
    }

    pub(crate) async fn user(&self, name: &str, extra: Value) -> String {
        let mut body = json!({"schemas": [urn::USER], "userName": name});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.post("/Users", body).await.expect(201).id()
    }

    pub(crate) async fn group(&self, name: &str, members: &[&str]) -> String {
        let members: Vec<Value> = members.iter().map(|id| json!({"value": id})).collect();
        let body = json!({"schemas": [urn::GROUP], "displayName": name, "members": members});
        self.post("/Groups", body).await.expect(201).id()
    }
}

pub(crate) fn acme() -> Api {
    Api::new().tenant("acme")
}

pub(crate) fn query(filter: &str) -> String {
    filter
        .bytes()
        .map(|b| match b {
            b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) fn names<'a>(list: &'a Value, attribute: &str) -> Vec<&'a str> {
    list["Resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| resource[attribute].as_str().unwrap())
        .collect()
}
