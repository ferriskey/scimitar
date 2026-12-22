use std::fmt;
use std::str::FromStr;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("`{0}` is not a valid xsd:dateTime")]
pub struct InvalidDateTime(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DateTime(OffsetDateTime);

impl DateTime {
    pub fn now() -> Self {
        Self(OffsetDateTime::now_utc())
    }

    pub fn unix_timestamp_nanos(&self) -> i128 {
        self.0.unix_timestamp_nanos()
    }
}

impl From<SystemTime> for DateTime {
    fn from(instant: SystemTime) -> Self {
        Self(instant.into())
    }
}

impl From<DateTime> for SystemTime {
    fn from(date_time: DateTime) -> Self {
        date_time.0.into()
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.format(&Rfc3339).map_err(|_| fmt::Error)?)
    }
}

impl FromStr for DateTime {
    type Err = InvalidDateTime;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        OffsetDateTime::parse(raw, &Rfc3339)
            .or_else(|_| OffsetDateTime::parse(&format!("{raw}Z"), &Rfc3339))
            .ok()
            .filter(|parsed| parsed.format(&Rfc3339).is_ok())
            .map(Self)
            .ok_or_else(|| InvalidDateTime(raw.to_owned()))
    }
}

impl TryFrom<String> for DateTime {
    type Error = InvalidDateTime;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl From<DateTime> for String {
    fn from(date_time: DateTime) -> Self {
        date_time.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_rfc_representation() {
        for raw in ["2011-08-01T21:32:44.882Z", "2010-01-23T04:56:22Z"] {
            assert_eq!(raw.parse::<DateTime>().unwrap().to_string(), raw);
        }
    }

    #[test]
    fn reads_a_missing_zone_as_utc() {
        let without_zone: DateTime = "2008-01-23T04:56:22".parse().unwrap();
        assert_eq!(without_zone, "2008-01-23T04:56:22Z".parse().unwrap());
    }

    #[test]
    fn compares_chronologically_across_offsets() {
        let paris: DateTime = "2011-05-13T06:42:34+02:00".parse().unwrap();
        assert_eq!(paris, "2011-05-13T04:42:34Z".parse().unwrap());
    }

    #[test]
    fn rejects_malformed_values() {
        for raw in [
            "",
            "2011-05-13",
            "01-23-2017 00:00:00",
            "2011-13-01T00:00:00Z",
            "é",
        ] {
            assert!(raw.parse::<DateTime>().is_err(), "{raw:?}");
        }
    }
}
