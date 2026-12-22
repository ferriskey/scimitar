use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("`{0}` is not a valid entity tag")]
pub struct InvalidETag(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ETag {
    opaque: Box<str>,
    weak: bool,
}

impl ETag {
    pub fn weak(opaque: impl Into<Box<str>>) -> Result<Self, InvalidETag> {
        Self::new(opaque.into(), true)
    }

    pub fn strong(opaque: impl Into<Box<str>>) -> Result<Self, InvalidETag> {
        Self::new(opaque.into(), false)
    }

    fn new(opaque: Box<str>, weak: bool) -> Result<Self, InvalidETag> {
        if opaque.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
            Ok(Self { opaque, weak })
        } else {
            Err(InvalidETag(opaque.into()))
        }
    }

    pub fn opaque(&self) -> &str {
        &self.opaque
    }

    pub fn is_weak(&self) -> bool {
        self.weak
    }

    pub fn weak_eq(&self, other: &Self) -> bool {
        self.opaque == other.opaque
    }
}

impl fmt::Display for ETag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = if self.weak { "W/" } else { "" };
        write!(f, "{prefix}\"{}\"", self.opaque)
    }
}

impl FromStr for ETag {
    type Err = InvalidETag;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let (weak, quoted) = match raw.strip_prefix("W/") {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        quoted
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .ok_or_else(|| InvalidETag(raw.to_owned()))
            .and_then(|opaque| Self::new(opaque.into(), weak))
    }
}

impl TryFrom<String> for ETag {
    type Error = InvalidETag;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl From<ETag> for String {
    fn from(tag: ETag) -> Self {
        tag.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_weak_and_strong_tags() {
        for raw in ["W/\"a330bc54f0671c9\"", "\"abc\"", "\"\""] {
            assert_eq!(raw.parse::<ETag>().unwrap().to_string(), raw);
        }
    }

    #[test]
    fn rejects_malformed_tags() {
        for raw in [
            "",
            "\"",
            "abc",
            "w/\"abc\"",
            "W/abc",
            "\"a\"b\"",
            "\"a b\"",
            "\"a\nb\"",
        ] {
            assert!(raw.parse::<ETag>().is_err(), "{raw:?}");
        }
    }

    #[test]
    fn weak_comparison_ignores_strength() {
        let weak = ETag::weak("1").unwrap();
        let strong = ETag::strong("1").unwrap();
        assert_ne!(weak, strong);
        assert!(weak.weak_eq(&strong));
    }
}
