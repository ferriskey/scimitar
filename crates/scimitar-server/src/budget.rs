use std::sync::{Mutex, PoisonError};

use serde_json::Value;

use crate::error::ProviderError;

#[derive(Debug)]
pub(crate) struct Budget {
    remaining: Mutex<usize>,
}

impl Budget {
    pub(crate) fn new(units: usize) -> Self {
        Self {
            remaining: Mutex::new(units),
        }
    }

    pub(crate) fn spend(&self, units: usize) -> Result<(), ProviderError> {
        let mut remaining = self
            .remaining
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let left = remaining.checked_sub(units);
        *remaining = left.unwrap_or(0);
        if left.is_none() {
            return Err(ProviderError::TooLarge(
                "The request needs more work than the service accepts".to_owned(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn element_count(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(members) => members.values().map(element_count).sum(),
        _ => 1,
    }
}
