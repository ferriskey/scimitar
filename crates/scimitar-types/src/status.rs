use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serializer};

pub(crate) fn serialize<S: Serializer>(status: &u16, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(status)
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let raw = String::deserialize(deserializer)?;
    raw.parse()
        .ok()
        .filter(|status| (100..600).contains(status))
        .ok_or_else(|| D::Error::custom(format_args!("`{raw}` is not an HTTP status code")))
}
