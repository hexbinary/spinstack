//! Peloton's times: whole seconds since the Unix epoch.

use jiff::Timestamp;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

/// For `#[serde(default, deserialize_with = "...")]` on an
/// `Option<Timestamp>`: missing and `null` are `None`.
pub(crate) fn optional_epoch_seconds<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Timestamp>, D::Error> {
    Option::<i64>::deserialize(deserializer)?
        .map(|seconds| {
            Timestamp::from_second(seconds).map_err(|_| D::Error::custom("time out of range"))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct At {
        #[serde(default, deserialize_with = "optional_epoch_seconds")]
        at: Option<Timestamp>,
    }

    fn at(json: &str) -> Result<Option<Timestamp>, serde_json::Error> {
        serde_json::from_str::<At>(json).map(|a| a.at)
    }

    #[test]
    fn reads_seconds_null_and_missing() {
        assert_eq!(
            at(r#"{"at": 1800000000}"#).unwrap(),
            Some(Timestamp::from_second(1_800_000_000).unwrap())
        );
        assert_eq!(at(r#"{"at": null}"#).unwrap(), None);
        assert_eq!(at("{}").unwrap(), None);
        assert!(at(r#"{"at": 99999999999999}"#).is_err());
        assert!(at(r#"{"at": "soon"}"#).is_err());
    }
}
