//! Decoding Peloton's JSON (ADR-0001 §8).

use serde::de::DeserializeOwned;

use crate::Error;

/// Decodes `bytes` as `T`. On failure the error names where decoding failed
/// (e.g. `workouts[3].ride.id`), never the value found there, which can be
/// personal data or a token.
pub(crate) fn json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    serde_path_to_error::deserialize(&mut deserializer).map_err(|err| Error::Decode {
        path: err.path().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Outer {
        #[allow(dead_code)]
        items: Vec<Inner>,
    }

    #[derive(Debug, Deserialize)]
    struct Inner {
        #[allow(dead_code)]
        id: u32,
    }

    #[test]
    fn errors_name_the_path_not_the_value() {
        let err = json::<Outer>(br#"{"items": [{"id": 1}, {"id": "secret-value"}]}"#).unwrap_err();
        let Error::Decode { path } = &err else {
            panic!("expected Decode, got {err:?}");
        };
        assert_eq!(path, "items[1].id");
        assert!(!err.to_string().contains("secret-value"));
    }
}
