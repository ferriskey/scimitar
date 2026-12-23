use std::fmt;
use std::time::Duration;

use reqwest::redirect::{Attempt, Policy};
use reqwest::{Client, StatusCode, Url};
use thiserror::Error;

use crate::client::{Inner, ScimClient};
use crate::endpoint::Endpoint;
use crate::retry::RetryPolicy;
use crate::token::TokenProvider;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_SIZE: usize = 16 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = concat!("scimitar-client/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum InvalidConfig {
    #[error("the base URL is not an absolute URL")]
    NotAUrl,
    #[error("the base URL must not contain credentials, a query or a fragment")]
    UnexpectedPart,
    #[error("the base URL must use https, or http when `allow_http` is set")]
    Scheme,
    #[error("the HTTP client cannot be created")]
    HttpClient(#[source] reqwest::Error),
}

pub fn same_origin_redirects() -> Policy {
    Policy::custom(|attempt: Attempt<'_>| {
        let keeps_request = matches!(
            attempt.status(),
            StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT
        );
        let is_same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if keeps_request && is_same_origin && attempt.previous().len() <= MAX_REDIRECTS {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

#[must_use]
pub struct ClientBuilder<A> {
    base_url: String,
    tokens: A,
    http: Option<Client>,
    retry: RetryPolicy,
    timeout: Duration,
    max_response_size: usize,
    allows_http: bool,
}

impl<A> fmt::Debug for ClientBuilder<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("retry", &self.retry)
            .field("timeout", &self.timeout)
            .field("max_response_size", &self.max_response_size)
            .field("allows_http", &self.allows_http)
            .finish_non_exhaustive()
    }
}

impl<A: TokenProvider> ClientBuilder<A> {
    pub(crate) fn new(base_url: String, tokens: A) -> Self {
        Self {
            base_url,
            tokens,
            http: None,
            retry: RetryPolicy::default(),
            timeout: REQUEST_TIMEOUT,
            max_response_size: MAX_RESPONSE_SIZE,
            allows_http: false,
        }
    }

    pub fn http_client(mut self, http: Client) -> Self {
        self.http = Some(http);
        self
    }

    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.retry = policy;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn max_response_size(mut self, bytes: usize) -> Self {
        self.max_response_size = bytes;
        self
    }

    pub fn allow_http(mut self) -> Self {
        self.allows_http = true;
        self
    }

    pub fn build(self) -> Result<ScimClient<A>, InvalidConfig> {
        let base: Url = self.base_url.parse().map_err(|_| InvalidConfig::NotAUrl)?;
        if !(base.scheme() == "https" || base.scheme() == "http" && self.allows_http) {
            return Err(InvalidConfig::Scheme);
        }
        let has_credentials = !base.username().is_empty() || base.password().is_some();
        if has_credentials || base.query().is_some() || base.fragment().is_some() {
            return Err(InvalidConfig::UnexpectedPart);
        }
        let http = match self.http {
            Some(http) => http,
            None => Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(CONNECT_TIMEOUT)
                .redirect(same_origin_redirects())
                .build()
                .map_err(InvalidConfig::HttpClient)?,
        };
        Ok(ScimClient::from_inner(Inner {
            endpoint: Endpoint::new(base).ok_or(InvalidConfig::NotAUrl)?,
            tokens: self.tokens,
            http,
            retry: self.retry,
            timeout: self.timeout,
            max_response_size: self.max_response_size,
        }))
    }
}
