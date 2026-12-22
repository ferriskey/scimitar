#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

#[cfg(feature = "client")]
pub use scimitar_client as client;
#[cfg(feature = "filter")]
pub use scimitar_filter as filter;
#[cfg(feature = "server")]
pub use scimitar_server as server;
pub use scimitar_types as types;
