//! Unofficial client for the Peloton API.
//!
//! `spinstack` is not affiliated with, endorsed by or supported by Peloton
//! Interactive, Inc. "Peloton" is a trademark of its owner and is used here
//! only to say what this crate talks to.
//!
//! The crate ships no Peloton client credentials: the caller supplies the
//! OAuth client id and any other values Peloton's web app uses. See the
//! README for where they come from.
//!
//! # Logging in
//!
//! ```no_run
//! use spinstack::SecretString;
//! use spinstack::auth::{AuthConfig, Authenticator};
//! use spinstack::store::{FileStore, TokenStore as _};
//!
//! # async fn example() -> Result<(), spinstack::Error> {
//! let config = AuthConfig::new(
//!     std::env::var("PELOTON_CLIENT_ID").unwrap_or_default(),
//!     "my-app/1.0 (+https://example.com/my-app)",
//! );
//! let auth = Authenticator::new(config)?;
//! let store = FileStore::new("tokens.json");
//!
//! // Unattended, with a password from somewhere safe (never a plain file).
//! let password = SecretString::from(std::env::var("PELOTON_PASSWORD").unwrap_or_default());
//! let tokens = auth.login_with_password("rider@example.com", &password).await?;
//! store.save(&tokens).await?;
//!
//! // Or in a browser, 2FA included: show the URL, take back where it lands.
//! let login = auth.start_browser_login()?;
//! eprintln!("Log in at {}", login.url());
//! let landed_on = String::new(); // read from the user
//! let tokens = auth.finish_browser_login(login, &landed_on).await?;
//! store.save(&tokens).await?;
//!
//! // Later: refresh, and save the rotated tokens before using them.
//! let tokens = auth.refresh(&tokens).await?;
//! store.save(&tokens).await?;
//! # Ok(())
//! # }
//! ```

pub mod account;
pub mod auth;
pub mod classes;
pub mod client;
mod decode;
mod error;
mod favorites;
mod http;
pub mod ids;
pub mod performance;
pub mod schedule;
pub mod stack;
pub mod store;
mod time;
mod token;
mod unmodelled;
pub mod workouts;

pub use account::{AchievementCategory, Me, Overview};
pub use classes::{ClassDetails, ClassPage, ClassQuery, Instructor, LibraryMetadata, Ride};
pub use client::{Client, ClientBuilder, PasswordSource};
pub use error::{Error, StoreError};
pub use performance::PerformanceGraph;
pub use schedule::{ScheduleEntry, ScheduledClass};
pub use stack::Stack;
pub use token::TokenSet;
pub use unmodelled::Unmodelled;
pub use workouts::{Workout, WorkoutPage};

// Types from other crates that appear in spinstack's API, re-exported so a
// caller does not have to depend on those crates (and match their versions)
// to use it.
pub use jiff::Timestamp;
pub use secrecy::{ExposeSecret, SecretString};
pub use url::Url;
