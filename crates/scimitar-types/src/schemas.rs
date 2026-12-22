use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::urn;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum InvalidSchemaSet {
    #[error("`schemas` must contain at least one URI")]
    Empty,
    #[error("`schemas` contains `{0}` more than once")]
    Duplicate(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
pub struct SchemaSet(Vec<String>);

impl SchemaSet {
    pub fn of(uri: impl Into<String>) -> Self {
        Self(vec![uri.into()])
    }

    pub fn contains(&self, uri: &str) -> bool {
        self.0.iter().any(|known| known.eq_ignore_ascii_case(uri))
    }

    pub fn insert(&mut self, uri: impl Into<String>) -> bool {
        let uri = uri.into();
        let is_new = !self.contains(&uri);
        if is_new {
            self.0.push(uri);
        }
        is_new
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }
}

impl PartialEq for SchemaSet {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.iter().all(|uri| other.contains(uri))
    }
}

impl Eq for SchemaSet {}

impl TryFrom<Vec<String>> for SchemaSet {
    type Error = InvalidSchemaSet;

    fn try_from(uris: Vec<String>) -> Result<Self, Self::Error> {
        let mut set = Self(Vec::with_capacity(uris.len()));
        for uri in uris {
            if set.contains(&uri) {
                return Err(InvalidSchemaSet::Duplicate(uri));
            }
            set.0.push(uri);
        }
        if set.0.is_empty() {
            return Err(InvalidSchemaSet::Empty);
        }
        Ok(set)
    }
}

impl From<SchemaSet> for Vec<String> {
    fn from(set: SchemaSet) -> Self {
        set.0
    }
}

fn containing<'de, D: Deserializer<'de>>(
    deserializer: D,
    required: &str,
) -> Result<SchemaSet, D::Error> {
    let set = SchemaSet::deserialize(deserializer)?;
    if set.contains(required) {
        Ok(set)
    } else {
        Err(D::Error::custom(format_args!(
            "`schemas` must contain `{required}`"
        )))
    }
}

pub(crate) fn containing_user<'de, D: Deserializer<'de>>(d: D) -> Result<SchemaSet, D::Error> {
    containing(d, urn::USER)
}

pub(crate) fn containing_group<'de, D: Deserializer<'de>>(d: D) -> Result<SchemaSet, D::Error> {
    containing(d, urn::GROUP)
}

macro_rules! fixed_schema {
    ($($name:ident => $uri:expr;)+) => {$(
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name;

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                [$uri].serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                containing(deserializer, $uri).map(|_| Self)
            }
        }
    )+};
}

fixed_schema! {
    ListResponseSchema => urn::LIST_RESPONSE;
    SearchRequestSchema => urn::SEARCH_REQUEST;
    PatchOpSchema => urn::PATCH_OP;
    BulkRequestSchema => urn::BULK_REQUEST;
    BulkResponseSchema => urn::BULK_RESPONSE;
    ErrorSchema => urn::ERROR;
    ServiceProviderConfigSchema => urn::SERVICE_PROVIDER_CONFIG;
    ResourceTypeSchema => urn::RESOURCE_TYPE;
    SchemaDefinitionSchema => urn::SCHEMA;
}
