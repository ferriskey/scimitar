#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod builder;
mod client;
mod endpoint;
mod error;
mod normalize;
mod pages;
mod response;
mod retry;
mod token;

pub use builder::{ClientBuilder, InvalidConfig, same_origin_redirects};
pub use client::ScimClient;
pub use error::{DecodeError, Error, ServiceError};
pub use pages::Pages;
pub use reqwest;
pub use response::Saved;
pub use retry::RetryPolicy;
pub use token::{BearerToken, InvalidToken, TokenProvider};
