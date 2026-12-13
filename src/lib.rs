//! Unofficial client for the Peloton API.
//!
//! `spinstack` is not affiliated with, endorsed by or supported by Peloton
//! Interactive, Inc. "Peloton" is a trademark of its owner and is used here
//! only to say what this crate talks to.
//!
//! The crate ships no Peloton client credentials: the caller supplies the
//! OAuth client id and any other values Peloton's web app uses. See the
//! README for where they come from.

mod error;
pub mod ids;
pub mod store;
mod token;

pub use error::{Error, StoreError};
pub use token::TokenSet;
