use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use crate::error::ParseError;
use crate::expr::ValuePath;
use crate::parser::{Limits, Parser};

#[derive(Clone, Debug)]
pub struct AttrName(Box<str>);

impl AttrName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let mut bytes = raw.bytes();
        let starts_well = bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'$');
        let continues_well =
            bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'$'));
        (starts_well && continues_well && raw != "$").then(|| Self(raw.into()))
    }
}

impl PartialEq for AttrName {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for AttrName {}

impl PartialEq<str> for AttrName {
    fn eq(&self, other: &str) -> bool {
        self.0.eq_ignore_ascii_case(other)
    }
}

impl Hash for AttrName {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_case(&self.0, state);
    }
}

impl fmt::Display for AttrName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for AttrName {
    type Err = ParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw).ok_or_else(|| ParseError::invalid_path(raw, 0))
    }
}

fn hash_ignoring_case<H: Hasher>(text: &str, state: &mut H) {
    for byte in text.bytes() {
        state.write_u8(byte.to_ascii_lowercase());
    }
    state.write_u8(0xff);
}

#[derive(Clone, Debug)]
pub struct AttrPath {
    schema: Option<Box<str>>,
    name: AttrName,
    sub_attribute: Option<AttrName>,
}

impl AttrPath {
    pub fn new(name: AttrName) -> Self {
        Self {
            schema: None,
            name,
            sub_attribute: None,
        }
    }

    #[must_use]
    pub fn with_sub_attribute(self, sub_attribute: AttrName) -> Self {
        Self {
            sub_attribute: Some(sub_attribute),
            ..self
        }
    }

    #[must_use]
    pub fn without_sub_attribute(self) -> Self {
        Self {
            sub_attribute: None,
            ..self
        }
    }

    pub fn schema(&self) -> Option<&str> {
        self.schema.as_deref()
    }

    pub fn name(&self) -> &AttrName {
        &self.name
    }

    pub fn sub_attribute(&self) -> Option<&AttrName> {
        self.sub_attribute.as_ref()
    }

    pub(crate) fn parse_token(raw: &str) -> Option<Self> {
        let (schema, attribute) = match raw.rsplit_once(':') {
            Some((schema, attribute)) => (Some(schema), attribute),
            None => (None, raw),
        };
        let (name, sub_attribute) = match attribute.split_once('.') {
            Some((name, sub)) => (name, Some(sub)),
            None => (attribute, None),
        };
        if !schema.is_none_or(is_schema_uri) {
            return None;
        }
        Some(Self {
            schema: schema.map(Into::into),
            name: AttrName::parse(name)?,
            sub_attribute: match sub_attribute {
                Some(sub) => Some(AttrName::parse(sub)?),
                None => None,
            },
        })
    }
}

fn is_schema_uri(uri: &str) -> bool {
    let is_uri_byte = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/?#@!$&'*+,;=%".contains(&b);
    uri.contains(':')
        && uri.starts_with(|c: char| c.is_ascii_alphabetic())
        && uri.bytes().all(is_uri_byte)
}

impl PartialEq for AttrPath {
    fn eq(&self, other: &Self) -> bool {
        let same_schema = match (self.schema(), other.schema()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (None, None) => true,
            _ => false,
        };
        same_schema && self.name == other.name && self.sub_attribute == other.sub_attribute
    }
}

impl Eq for AttrPath {}

impl Hash for AttrPath {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ignoring_case(self.schema().unwrap_or_default(), state);
        self.name.hash(state);
        self.sub_attribute.hash(state);
    }
}

impl fmt::Display for AttrPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(schema) = &self.schema {
            write!(f, "{schema}:")?;
        }
        write!(f, "{}", self.name)?;
        match &self.sub_attribute {
            Some(sub) => write!(f, ".{sub}"),
            None => Ok(()),
        }
    }
}

impl FromStr for AttrPath {
    type Err = ParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Parser::new(raw, Limits::default())?.whole(Parser::attr_path)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatchPath {
    Attribute(AttrPath),
    Value {
        selector: ValuePath,
        sub_attribute: Option<AttrName>,
    },
}

impl PatchPath {
    pub fn parse(raw: &str, limits: Limits) -> Result<Self, ParseError> {
        Parser::new(raw, limits)?.whole(Parser::patch_path)
    }
}

impl fmt::Display for PatchPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Attribute(path) => path.fmt(f),
            Self::Value {
                selector,
                sub_attribute: None,
            } => selector.fmt(f),
            Self::Value {
                selector,
                sub_attribute: Some(sub),
            } => write!(f, "{selector}.{sub}"),
        }
    }
}

impl FromStr for PatchPath {
    type Err = ParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw, Limits::default())
    }
}
