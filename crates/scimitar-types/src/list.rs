use serde::{Deserialize, Serialize};

use crate::nullable::null_as_default;
use crate::schemas::ListResponseSchema;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "T: Deserialize<'de>"))]
#[non_exhaustive]
pub struct ListResponse<T> {
    pub schemas: ListResponseSchema,
    pub total_results: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items_per_page: Option<usize>,
    #[serde(rename = "Resources", default, deserialize_with = "null_as_default")]
    pub resources: Vec<T>,
}

impl<T> ListResponse<T> {
    pub fn page(resources: Vec<T>, start_index: usize, total_results: usize) -> Self {
        Self {
            schemas: ListResponseSchema,
            total_results,
            start_index: Some(start_index),
            items_per_page: Some(resources.len()),
            resources,
        }
    }
}
