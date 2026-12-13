//! Decoding Peloton's JSON (ADR-0001 §8).

use std::sync::{Mutex, PoisonError};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::Error;

/// A response type that keeps the fields it does not model.
pub(crate) trait Extra {
    /// The type's name, as logged.
    const NAME: &'static str;
    /// Fields spinstack does not model, by name.
    fn extra(&self) -> &Map<String, Value>;
    /// Calls [`log_unmodelled`] on each nested response type.
    fn log_nested(&self) {}
}

/// Decodes `value` as `T`; a failure names its path under `prefix`.
pub(crate) fn value<T: DeserializeOwned>(value: Value, prefix: &str) -> Result<T, Error> {
    serde_path_to_error::deserialize(value).map_err(|err| {
        let path = err.path().to_string();
        Error::Decode {
            path: if path == "." {
                prefix.to_owned()
            } else {
                format!("{prefix}.{path}")
            },
        }
    })
}

/// Implements [`Extra`] for a response type with an `extra` field; the
/// listed fields (each a `Vec` or an `Option` of response types) are logged
/// as nested types.
macro_rules! impl_extra {
    ($ty:ident $(, $nested:ident)*) => {
        impl $crate::decode::Extra for $ty {
            const NAME: &'static str = stringify!($ty);
            fn extra(&self) -> &serde_json::Map<String, serde_json::Value> {
                &self.extra
            }
            fn log_nested(&self) {
                $( (&self.$nested).into_iter().for_each($crate::decode::log_unmodelled); )*
            }
        }
    };
}
pub(crate) use impl_extra;

/// Decodes `bytes` as `T`, as [`json`] does, and logs the names of the
/// fields `T` does not model, at `debug`, once per type per process. Only
/// names are logged: values can be personal data.
pub(crate) fn typed<T: DeserializeOwned + Extra>(bytes: &[u8]) -> Result<T, Error> {
    let value: T = json(bytes)?;
    log_unmodelled(&value);
    Ok(value)
}

/// Logs `value`'s unmodelled field names, then its nested types'.
pub(crate) fn log_unmodelled<T: Extra>(value: &T) {
    log_names(T::NAME, value.extra());
    value.log_nested();
}

fn log_names(name: &'static str, extra: &Map<String, Value>) {
    static LOGGED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if extra.is_empty() {
        return;
    }
    let mut logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
    if logged.contains(&name) {
        return;
    }
    logged.push(name);
    let fields: Vec<&str> = extra.keys().map(String::as_str).collect();
    tracing::debug!(r#type = name, ?fields, "fields spinstack does not model");
}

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
