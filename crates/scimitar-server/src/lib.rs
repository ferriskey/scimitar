#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod budget;
mod bulk;
mod canonical;
mod config;
mod context;
mod discovery;
mod error;
mod filter;
mod memory;
mod patch;
mod projection;
mod provider;
mod query;
mod respond;
mod router;
mod schema;
mod service;

pub use config::{PatchResponse, ServerConfig, UnknownAttributes};
pub use context::{RequestContext, Tenant};
pub use error::{ProviderError, ScimError};
pub use memory::InMemoryProvider;
pub use patch::{Patch, PatchAction, PatchOutcome, PatchTarget};
pub use projection::Projection;
pub use provider::{Page, Precondition, ResourceProvider, ScimProvider, modify};
pub use query::{ListQuery, Sort};
pub use respond::SCIM_MEDIA_TYPE;
pub use router::router;
pub use schema::{InvalidExtension, ResourceSchema};
