//! The fields of a response that spinstack has no type for.

use std::fmt;
use std::ops::Deref;

use serde::Deserialize;
use serde_json::{Map, Value};

/// The fields of a response that spinstack does not model, by name, as
/// Peloton sent them.
///
/// Read it like a [`serde_json::Map`] (it dereferences to one). Its `Debug`
/// output lists only the field **names**: Peloton's responses carry
/// personal data and even third-party tokens (`/api/me` includes the
/// member's email, phone number, birthday and a `facebook_access_token`),
/// and `Debug` output ends up in logs.
#[derive(Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Unmodelled(Map<String, Value>);

impl Unmodelled {
    /// The fields as a plain JSON map.
    #[must_use]
    pub fn into_inner(self) -> Map<String, Value> {
        self.0
    }
}

impl Deref for Unmodelled {
    type Target = Map<String, Value>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Debug for Unmodelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unmodelled ")?;
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn debug_shows_names_never_values() {
        let fields: Unmodelled = serde_json::from_value(json!({
            "email": "rider@example.test",
            "facebook_access_token": "synthetic-third-party-token",
        }))
        .unwrap();
        let shown = format!("{fields:?}");
        assert!(shown.contains("facebook_access_token"), "{shown}");
        assert!(!shown.contains("synthetic-third-party-token"), "{shown}");
        assert!(!shown.contains("rider@example.test"), "{shown}");
        assert_eq!(fields["email"], "rider@example.test");
    }
}
