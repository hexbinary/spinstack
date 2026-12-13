//! Bookmarks ("favorites"): classes the member has saved.

use serde_json::json;

use crate::Error;
use crate::client::Client;
use crate::ids::RideId;

impl Client {
    /// Bookmarks a class, and checks that the class now reads as
    /// bookmarked.
    ///
    /// # Errors
    ///
    /// [`Error::NotReflected`] if the class does not read as bookmarked
    /// afterwards; otherwise as [`Client::get_json`] and
    /// [`Client::class_details`].
    pub async fn add_favorite(&self, ride: &RideId) -> Result<(), Error> {
        self.set_favorite(ride, true).await
    }

    /// Removes a class's bookmark, and checks that it is gone.
    ///
    /// # Errors
    ///
    /// As [`Client::add_favorite`].
    pub async fn remove_favorite(&self, ride: &RideId) -> Result<(), Error> {
        self.set_favorite(ride, false).await
    }

    async fn set_favorite(&self, ride: &RideId, bookmarked: bool) -> Result<(), Error> {
        let action = if bookmarked { "create" } else { "delete" };
        let url = self.api_url(&format!("/api/favorites/{action}"))?;
        // The answer is not evidence; the class's flag, read back, is.
        self.post_json(&url, &json!({ "ride_id": ride.as_str() }))
            .await?;
        let found = self.class_details(ride).await?.ride.is_favorite;
        if found == Some(bookmarked) {
            Ok(())
        } else {
            Err(Error::NotReflected {
                expected: format!("{ride} bookmarked: {bookmarked}"),
                found: format!("bookmarked: {found:?}"),
            })
        }
    }
}
