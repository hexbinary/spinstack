//! Peloton's GraphQL gateway: the Stack and the schedule live there.
//!
//! The gateway answers 200 for nearly everything. Errors arrive in the
//! body's `errors`, refusals as union members (`CannotScheduleClassError`)
//! in `data`, and a write it ignored as plain success, which is why every
//! write in spinstack is verified by reading it back (ADR-0001 §7).

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Client;
use crate::{Error, decode};

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

/// Only the code is read: the message can repeat the input sent.
#[derive(Deserialize)]
struct GraphQlError {
    #[serde(default)]
    extensions: Option<Extensions>,
}

#[derive(Deserialize)]
struct Extensions {
    code: Option<String>,
}

/// A union member, as the gateway sends it: its type name and its fields.
#[derive(Deserialize)]
pub(crate) struct Member {
    #[serde(rename = "__typename")]
    pub(crate) typename: String,
    #[serde(flatten)]
    pub(crate) fields: Value,
}

impl Member {
    /// The member's fields as `T` if it is a `expected`; any other member
    /// is the gateway refusing, [`Error::Refused`].
    pub(crate) fn expect<T: DeserializeOwned>(
        self,
        expected: &str,
        path: &str,
    ) -> Result<T, Error> {
        if self.typename == expected {
            decode::value(self.fields, path)
        } else {
            Err(Error::Refused {
                kind: self.typename,
            })
        }
    }
}

impl Client {
    /// Sends a GraphQL document to the gateway and returns the whole answer,
    /// `data` and `errors` included, as it came.
    ///
    /// For operations spinstack has no method for (ADR-0001 §8). Nothing
    /// is verified: a write sent this way is not read back.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`], except that GraphQL errors are part of the
    /// returned value, not an `Err`.
    pub async fn graphql_raw(&self, document: &str, variables: Value) -> Result<Value, Error> {
        let body = json!({ "query": document, "variables": variables });
        decode::json(&self.post_json(&self.inner.gateway, &body).await?)
    }

    /// Sends operation `operation` and decodes its `data` as `T`.
    pub(crate) async fn graphql<T: DeserializeOwned>(
        &self,
        operation: &str,
        document: &str,
        variables: Value,
    ) -> Result<T, Error> {
        let body = json!({
            "operationName": operation,
            "query": document,
            "variables": variables,
        });
        let response: Response = decode::json(&self.post_json(&self.inner.gateway, &body).await?)?;
        if !response.errors.is_empty() {
            return Err(Error::GraphQl {
                codes: response
                    .errors
                    .into_iter()
                    .filter_map(|e| e.extensions.and_then(|x| x.code))
                    .collect(),
            });
        }
        let data = response.data.ok_or(Error::Decode {
            path: "data".to_owned(),
        })?;
        decode::value(data, "data")
    }
}
