//! Helpers the typed-read tests share. Every value is synthetic.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;
use serde_json::Value;
use spinstack::auth::AuthConfig;
use spinstack::store::{MemoryStore, TokenStore as _};
use spinstack::{Client, TokenSet};
use url::Url;
use wiremock::MockServer;

/// A fixture from `tests/fixtures/`.
pub(crate) fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A client for `server`, holding valid tokens, unpaced.
pub(crate) async fn client(server: &MockServer) -> Client {
    let store = MemoryStore::new();
    store
        .save(&TokenSet {
            access_token: SecretString::from("access-1"),
            refresh_token: Some(SecretString::from("refresh-1")),
            expires_at: Timestamp::now()
                .checked_add(SignedDuration::from_hours(48))
                .unwrap(),
        })
        .await
        .unwrap();
    let base = Url::parse(&server.uri()).unwrap();
    Client::builder(
        AuthConfig::new("test-client-id", "spinstack-tests/1.0").with_auth_base(base.clone()),
    )
    .api_base(base)
    .token_store(store)
    .pace(Duration::ZERO)
    .build()
    .unwrap()
}
