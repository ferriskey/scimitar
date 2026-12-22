use std::sync::Arc;
use std::time::{Duration, SystemTime};

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, IF_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, Response, StatusCode, Url};
use scimitar_types::{
    BulkRequest, BulkResponse, ETag, ListResponse, PatchRequest, Resource, SearchRequest,
    ServiceProviderConfig,
};
use serde::Serialize;
use serde_json::Value;
use tokio::time::sleep;
use tracing::debug;

use crate::builder::{ClientBuilder, InvalidConfig};
use crate::endpoint::{Endpoint, set_query};
use crate::error::{Error, ServiceError};
use crate::normalize::{normalize_bulk, normalize_config, normalize_list};
use crate::pages::Pages;
use crate::response::{Received, Saved, typed};
use crate::retry::{Replay, RetryPolicy, may_have_been_applied, retry_after};
use crate::token::{BearerToken, TokenProvider};

const SCIM_JSON: &str = "application/scim+json";
const ACCEPTED: &str = "application/scim+json, application/json;q=0.9";
const MAX_ERROR_SIZE: usize = 64 * 1024;

#[derive(Debug)]
pub(crate) struct Inner<A> {
    pub(crate) endpoint: Endpoint,
    pub(crate) tokens: A,
    pub(crate) http: Client,
    pub(crate) retry: RetryPolicy,
    pub(crate) timeout: Duration,
    pub(crate) max_response_size: usize,
}

#[derive(Debug)]
pub struct ScimClient<A> {
    inner: Arc<Inner<A>>,
}

impl<A> Clone for ScimClient<A> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<A> ScimClient<A> {
    pub(crate) fn from_inner(inner: Inner<A>) -> Self {
        Self {
            inner: Arc::new(inner),
        }
    }
}

struct Call {
    method: Method,
    url: Url,
    body: Option<Vec<u8>>,
    if_match: Option<HeaderValue>,
    replay: Replay,
    needs_body: bool,
}

impl Call {
    fn new(method: Method, url: Url) -> Self {
        let replay = if method.is_idempotent() {
            Replay::Idempotent
        } else {
            Replay::OnlyIfRefused
        };
        Self {
            needs_body: method == Method::GET,
            method,
            url,
            body: None,
            if_match: None,
            replay,
        }
    }

    fn json(mut self, body: &impl Serialize) -> Result<Self, Error> {
        self.body = Some(serde_json::to_vec(body).map_err(Error::Encode)?);
        Ok(self)
    }

    fn if_match(mut self, version: Option<&ETag>) -> Self {
        self.if_match = version.and_then(|tag| HeaderValue::from_str(&tag.to_string()).ok());
        self
    }

    fn needs_body(mut self) -> Self {
        self.needs_body = true;
        self
    }

    fn safe_to_replay(mut self) -> Self {
        self.replay = Replay::Idempotent;
        self
    }
}

impl<A: TokenProvider> ScimClient<A> {
    pub fn new(base_url: impl Into<String>, tokens: A) -> Result<Self, InvalidConfig> {
        Self::builder(base_url, tokens).build()
    }

    pub fn builder(base_url: impl Into<String>, tokens: A) -> ClientBuilder<A> {
        ClientBuilder::new(base_url.into(), tokens)
    }

    pub async fn create<R: Resource>(&self, resource: &R) -> Result<Saved<R>, Error> {
        let url = self.inner.endpoint.join(R::ENDPOINT);
        let received = self
            .send(Call::new(Method::POST, url).json(resource)?)
            .await?;
        Saved::new(&received, None)
    }

    pub async fn get<R: Resource>(&self, id: &str) -> Result<R, Error> {
        self.get_without(id, &[]).await
    }

    pub async fn get_without<R: Resource>(&self, id: &str, excluded: &[&str]) -> Result<R, Error> {
        let mut url = self.inner.endpoint.resource::<R>(id)?;
        let excluded = (!excluded.is_empty()).then(|| excluded.join(","));
        set_query(&mut url, [("excludedAttributes", excluded)]);
        self.send(Call::new(Method::GET, url)).await?.resource()
    }

    pub async fn replace<R: Resource>(
        &self,
        id: &str,
        resource: &R,
        version: Option<&ETag>,
    ) -> Result<Saved<R>, Error> {
        let url = self.inner.endpoint.resource::<R>(id)?;
        let call = Call::new(Method::PUT, url)
            .json(resource)?
            .if_match(version);
        Saved::new(&self.send(call).await?, Some(id))
    }

    pub async fn patch<R: Resource>(
        &self,
        id: &str,
        patch: &PatchRequest,
        version: Option<&ETag>,
    ) -> Result<Saved<R>, Error> {
        let url = self.inner.endpoint.resource::<R>(id)?;
        let call = Call::new(Method::PATCH, url).json(patch)?.if_match(version);
        Saved::new(&self.send(call).await?, Some(id))
    }

    pub async fn delete<R: Resource>(&self, id: &str, version: Option<&ETag>) -> Result<(), Error> {
        let url = self.inner.endpoint.resource::<R>(id)?;
        self.send(Call::new(Method::DELETE, url).if_match(version))
            .await
            .map(drop)
    }

    pub async fn list<R: Resource>(
        &self,
        request: &SearchRequest,
    ) -> Result<ListResponse<R>, Error> {
        let url = self.inner.endpoint.list::<R>(request);
        typed_list(&self.send(Call::new(Method::GET, url)).await?)
    }

    pub async fn search<R: Resource>(
        &self,
        request: &SearchRequest,
    ) -> Result<ListResponse<R>, Error> {
        let url = self
            .inner
            .endpoint
            .join(&format!("{}/.search", R::ENDPOINT));
        let call = Call::new(Method::POST, url)
            .json(request)?
            .safe_to_replay()
            .needs_body();
        typed_list(&self.send(call).await?)
    }

    pub async fn find_by<R: Resource>(
        &self,
        attribute: &str,
        value: &str,
    ) -> Result<Vec<R>, Error> {
        let mut request = SearchRequest::default();
        request.filter = Some(format!("{attribute} eq {}", Value::from(value)));
        Ok(self.list(&request).await?.resources)
    }

    pub fn pages<R: Resource>(&self, request: SearchRequest) -> Pages<'_, A, R> {
        Pages::new(self, request)
    }

    pub async fn bulk(&self, request: &BulkRequest) -> Result<BulkResponse, Error> {
        let url = self.inner.endpoint.join("/Bulk");
        let call = Call::new(Method::POST, url).json(request)?.needs_body();
        let response = normalize_bulk(self.send(call).await?.message()?);
        serde_json::from_value(response).map_err(Error::decode)
    }

    pub async fn service_provider_config(&self) -> Result<ServiceProviderConfig, Error> {
        let url = self.inner.endpoint.join("/ServiceProviderConfig");
        let config = self.send(Call::new(Method::GET, url)).await?.message()?;
        serde_json::from_value(normalize_config(config)).map_err(Error::decode)
    }

    async fn token(&self, rejected: Option<&BearerToken>) -> Result<BearerToken, Error> {
        self.inner
            .tokens
            .token(rejected)
            .await
            .map_err(|error| Error::Token(Box::new(error)))
    }

    async fn send(&self, call: Call) -> Result<Received, Error> {
        let mut retries = 0;
        let mut was_refreshed = false;
        let mut may_be_applied = false;
        let mut token = self.token(None).await?;
        loop {
            let error = match self.attempt(&call, &token).await {
                Ok(received) => return Ok(received),
                Err(error) => error,
            };
            let status = error.status();
            if status == Some(StatusCode::UNAUTHORIZED) && !was_refreshed {
                let fresh = self.token(Some(&token)).await?;
                if fresh == token {
                    return Err(error);
                }
                was_refreshed = true;
                token = fresh;
                continue;
            }
            let is_already_deleted = may_be_applied
                && call.method == Method::DELETE
                && status == Some(StatusCode::NOT_FOUND);
            if is_already_deleted {
                return Ok(Received::default());
            }
            let wait = error.service().and_then(|error| error.retry_after);
            let delay = call
                .replay
                .allows(&error)
                .then(|| self.inner.retry.delay(retries, wait, fastrand::f64()))
                .flatten();
            let Some(delay) = delay else {
                return Err(error);
            };
            debug!(method = %call.method, retries, ?delay, ?status, "scim request retried");
            may_be_applied |= may_have_been_applied(&error);
            retries += 1;
            sleep(delay).await;
            token = self.token(None).await?;
        }
    }

    async fn attempt(&self, call: &Call, token: &BearerToken) -> Result<Received, Error> {
        let authorization = token
            .header()
            .map_err(|error| Error::Token(Box::new(error)))?;
        let mut request = self
            .inner
            .http
            .request(call.method.clone(), call.url.clone())
            .timeout(self.inner.timeout)
            .header(AUTHORIZATION, authorization)
            .header(ACCEPT, ACCEPTED);
        if let Some(body) = &call.body {
            request = request.header(CONTENT_TYPE, SCIM_JSON).body(body.clone());
        }
        if let Some(version) = &call.if_match {
            request = request.header(IF_MATCH, version);
        }
        let response = request.send().await.map_err(Error::transport)?;
        let status = response.status();
        if status.is_success() {
            let headers = response.headers().clone();
            let body = match read(response, self.inner.max_response_size).await {
                Err(_) if !call.needs_body => Vec::new(),
                body => body?,
            };
            return Ok(Received { headers, body });
        }
        let wait = retry_after(response.headers().get(RETRY_AFTER), SystemTime::now());
        let body = read(response, MAX_ERROR_SIZE).await.unwrap_or_default();
        Err(Error::Service(ServiceError::parse(status, wait, &body)))
    }
}

async fn read(mut response: Response, limit: usize) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(Error::transport)? {
        if body.len() + chunk.len() > limit {
            return Err(Error::ResponseTooLarge(limit));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn typed_list<R: Resource>(received: &Received) -> Result<ListResponse<R>, Error> {
    let list = normalize_list(received.message()?);
    let list: ListResponse<Value> = serde_json::from_value(list).map_err(Error::decode)?;
    let resources = list
        .resources
        .into_iter()
        .map(typed)
        .collect::<Result<Vec<R>, _>>()?;
    let mut page = ListResponse::page(resources, 1, list.total_results);
    page.start_index = list.start_index;
    page.items_per_page = list.items_per_page;
    Ok(page)
}
