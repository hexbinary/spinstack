// The README is the crate's front page, and its Rust examples are compiled
// as doctests on every check, so they cannot drift from the API.
#![doc = include_str!("../README.md")]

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
