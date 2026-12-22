use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("`{0}` is not an attribute of this resource and not a schema extension URI")]
pub struct NotAnExtensionUri(pub String);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Extensions(BTreeMap<String, Value>);

impl Extensions {
    pub fn get(&self, uri: &str) -> Option<&Value> {
        self.0.get(uri).or_else(|| {
            self.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(uri))
                .map(|(_, v)| v)
        })
    }

    pub fn insert(
        &mut self,
        uri: impl Into<String>,
        attributes: Value,
    ) -> Result<Option<Value>, NotAnExtensionUri> {
        let uri = uri.into();
        if !uri.contains(':') {
            return Err(NotAnExtensionUri(uri));
        }
        Ok(self.0.insert(uri, attributes))
    }

    pub fn remove(&mut self, uri: &str) -> Option<Value> {
        self.0.remove(uri)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0
            .iter()
            .map(|(uri, attributes)| (uri.as_str(), attributes))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'de> Deserialize<'de> for Extensions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut extensions = Self::default();
        for (uri, attributes) in BTreeMap::<String, Value>::deserialize(deserializer)? {
            extensions
                .insert(uri, attributes)
                .map_err(D::Error::custom)?;
        }
        Ok(extensions)
    }
}
