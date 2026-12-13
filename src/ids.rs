//! Peloton identifiers.
//!
//! Each kind of id is its own type (a *newtype*), so a [`WorkoutId`] cannot
//! be passed where a [`RideId`] is expected: the compiler catches the mix-up.
//! Ids are checked when they are created, so code holding one knows it is
//! well formed and safe to put in a URL path.

use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The string is not a valid id of the expected kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind}")]
pub struct ParseIdError {
    kind: &'static str,
}

/// Peloton's object ids are 32 lowercase hexadecimal characters.
fn is_hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Defines a 32-hex-character id type with parsing, display and serde.
///
/// A `macro_rules!` macro writes the same code for each type, so the three
/// id types below cannot drift apart.
macro_rules! hex_id {
    ($(#[$doc:meta])* $name:ident, $kind:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// The id as a string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = ParseIdError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                if is_hex32(s) {
                    Ok(Self(s.to_owned()))
                } else {
                    Err(ParseIdError { kind: $kind })
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        // Deserializing goes through `FromStr`, so an id read from a response
        // is checked exactly like one parsed from user input.
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                raw.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

hex_id!(
    /// A class in the library. Peloton's API calls classes "rides", whatever
    /// the discipline.
    RideId,
    "ride id"
);

hex_id!(
    /// One completed (or in-progress) workout of a user.
    WorkoutId,
    "workout id"
);

hex_id!(
    /// A Peloton member.
    UserId,
    "user id"
);

/// How the GraphQL gateway names an on-demand class: standard base64 of a
/// small JSON object holding the ride id.
///
/// The Stack and schedule operations take and return these, not [`RideId`]s.
/// [`ClassToken::from_ride`] builds one; parsing one that Peloton returned
/// keeps its exact string, so it can be sent back unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClassToken {
    encoded: String,
    ride: RideId,
}

/// The JSON inside a [`ClassToken`]. Unknown fields are refused, so a token
/// of a kind spinstack does not understand fails to parse instead of being
/// misread.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TokenPayload {
    #[serde(rename = "home_peloton_id")]
    _home: Option<String>,
    ride_id: RideId,
    #[serde(rename = "studio_peloton_id")]
    _studio: Option<String>,
    #[serde(rename = "type")]
    kind: String,
}

/// Real tokens are under 200 characters; anything far longer is refused
/// before decoding.
const MAX_TOKEN_LEN: usize = 512;

impl ClassToken {
    /// The token for the on-demand class `ride`, byte for byte as the
    /// gateway expects it.
    #[must_use]
    pub fn from_ride(ride: &RideId) -> Self {
        let json = format!(
            r#"{{"home_peloton_id": null, "ride_id": "{ride}", "studio_peloton_id": null, "type": "on_demand"}}"#
        );
        Self {
            encoded: STANDARD.encode(json),
            ride: ride.clone(),
        }
    }

    /// The base64 string sent to the gateway.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.encoded
    }

    /// The class this token names.
    #[must_use]
    pub fn ride_id(&self) -> &RideId {
        &self.ride
    }
}

impl FromStr for ClassToken {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const ERR: ParseIdError = ParseIdError {
            kind: "class token",
        };
        if s.is_empty() || s.len() > MAX_TOKEN_LEN {
            return Err(ERR);
        }
        let json = STANDARD.decode(s).map_err(|_| ERR)?;
        let payload: TokenPayload = serde_json::from_slice(&json).map_err(|_| ERR)?;
        if payload.kind != "on_demand" {
            return Err(ERR);
        }
        Ok(Self {
            encoded: s.to_owned(),
            ride: payload.ride_id,
        })
    }
}

impl fmt::Display for ClassToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encoded)
    }
}

impl Serialize for ClassToken {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.encoded)
    }
}

/// Goes through `FromStr`: a token read from a response is checked exactly
/// like one parsed from user input, and keeps its exact string.
impl<'de> Deserialize<'de> for ClassToken {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic ids: the right shape, not anyone's real data.
    const RIDE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn hex_ids_accept_32_lowercase_hex() {
        assert_eq!(RIDE.parse::<RideId>().unwrap().as_str(), RIDE);
    }

    #[test]
    fn hex_ids_reject_everything_else() {
        for bad in [
            "",
            "0123456789abcdef",                  // too short
            "0123456789abcdef0123456789abcdef0", // too long
            "0123456789ABCDEF0123456789ABCDEF",  // uppercase
            "0123456789abcdef0123456789abcdeg",  // not hex
            "../../../etc/passwd0123456789abcd", // path characters
        ] {
            assert!(bad.parse::<RideId>().is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn deserializing_an_id_validates_it() {
        assert!(serde_json::from_str::<WorkoutId>(&format!("\"{RIDE}\"")).is_ok());
        assert!(serde_json::from_str::<WorkoutId>("\"nope\"").is_err());
    }

    #[test]
    fn token_encoding_is_byte_exact() {
        let token = ClassToken::from_ride(&RIDE.parse().unwrap());
        let json = STANDARD.decode(token.as_str()).unwrap();
        assert_eq!(
            String::from_utf8(json).unwrap(),
            format!(
                r#"{{"home_peloton_id": null, "ride_id": "{RIDE}", "studio_peloton_id": null, "type": "on_demand"}}"#
            )
        );
    }

    #[test]
    fn token_round_trips_and_keeps_its_exact_string() {
        let ride: RideId = RIDE.parse().unwrap();
        let built = ClassToken::from_ride(&ride);
        let parsed: ClassToken = built.as_str().parse().unwrap();
        assert_eq!(parsed, built);
        assert_eq!(parsed.ride_id(), &ride);

        // A token Peloton formatted differently still parses, and keeps
        // Peloton's string rather than our re-encoding.
        let compact = STANDARD.encode(format!(
            r#"{{"ride_id":"{RIDE}","type":"on_demand","home_peloton_id":null,"studio_peloton_id":null}}"#
        ));
        let parsed: ClassToken = compact.parse().unwrap();
        assert_eq!(parsed.as_str(), compact);
        assert_eq!(parsed.ride_id(), &ride);
    }

    #[test]
    fn token_rejects_other_kinds_and_garbage() {
        let live = STANDARD.encode(format!(
            r#"{{"home_peloton_id": null, "ride_id": "{RIDE}", "studio_peloton_id": null, "type": "live"}}"#
        ));
        let extra = STANDARD.encode(format!(
            r#"{{"ride_id": "{RIDE}", "type": "on_demand", "surprise": 1}}"#
        ));
        for bad in [
            String::new(),
            "not base64!".to_owned(),
            STANDARD.encode("not json"),
            live,
            extra,
            "A".repeat(MAX_TOKEN_LEN + 4),
        ] {
            assert!(bad.parse::<ClassToken>().is_err(), "accepted {bad:?}");
        }
    }
}
