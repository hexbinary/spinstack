//! The logged-in member's own account.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Error;
use crate::client::Client;
use crate::decode::{self, Extra};
use crate::ids::UserId;
use crate::unmodelled::Unmodelled;

/// The logged-in member, from `/api/me`.
///
/// Only the id is required. Peloton sends many more fields; those spinstack
/// does not model yet are in the `extra` field, as they came.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Me {
    /// The member's user id.
    pub id: UserId,
    /// The member's leaderboard name.
    pub username: Option<String>,
    /// Fields spinstack does not model, by name.
    #[serde(flatten)]
    pub extra: Unmodelled,
}

impl Extra for Me {
    const NAME: &'static str = "Me";
    fn extra(&self) -> &Map<String, Value> {
        &self.extra
    }
}

impl Client {
    /// The logged-in member's account.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`], and [`Error::Decode`] if the response has
    /// no valid `id`.
    pub async fn me(&self) -> Result<Me, Error> {
        let url = self.api_url("/api/me")?;
        let me: Me = decode::typed(&self.get(&url, &[]).await?)?;
        // Ignored if another call is filling the cache at the same time.
        let _ = self.inner().user_id.set(me.id.clone());
        Ok(me)
    }

    /// The logged-in member's user id, fetched once and then cached.
    ///
    /// # Errors
    ///
    /// As [`Client::me`], on the first call.
    pub async fn user_id(&self) -> Result<UserId, Error> {
        self.inner()
            .user_id
            .get_or_try_init(|| async { self.me().await.map(|me| me.id) })
            .await
            .cloned()
    }
}
