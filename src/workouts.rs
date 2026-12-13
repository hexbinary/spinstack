//! The member's workouts, with the class each one followed.
//!
//! Required: the ids (a workout's, its class's) and the list itself.
//! Everything else is optional, and what spinstack does not model yet is
//! kept in each type's `extra` (ADR-0001 §8).

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Error;
use crate::classes::Ride;
use crate::client::Client;
use crate::decode::{self, Extra, log_unmodelled};
use crate::ids::{UserId, WorkoutId};
use crate::time::optional_epoch_seconds;
use crate::unmodelled::Unmodelled;

/// The joins that embed each workout's class and its instructor, saving a
/// request per workout.
const JOINS: (&str, &str) = ("joins", "ride,ride.instructor");

/// One page of the member's workouts, newest first.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct WorkoutPage {
    /// The workouts on this page.
    #[serde(rename = "data")]
    pub workouts: Vec<Workout>,
    /// This page's number, from 0.
    pub page: Option<u32>,
    /// How many pages there are at this page size.
    pub page_count: Option<u32>,
    /// How many workouts the member has in all.
    pub total: Option<u64>,
    /// Whether a later page exists.
    #[serde(default)]
    pub show_next: bool,
    /// Fields spinstack does not model (per-month counts, heart-rate zone
    /// totals, ...).
    #[serde(flatten)]
    pub extra: Unmodelled,
}

/// A workout: one session of the member's, with its totals.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Workout {
    /// The workout's id.
    pub id: WorkoutId,
    /// Whose workout it is.
    pub user_id: Option<UserId>,
    /// `cycling`, `running`, `strength`, `yoga`, ... as Peloton names it.
    pub fitness_discipline: Option<String>,
    /// `COMPLETE`, or `IN_PROGRESS` while it runs.
    pub status: Option<String>,
    /// When the workout started.
    #[serde(default, deserialize_with = "optional_epoch_seconds")]
    pub start_time: Option<Timestamp>,
    /// When it ended; `None` while in progress.
    #[serde(default, deserialize_with = "optional_epoch_seconds")]
    pub end_time: Option<Timestamp>,
    /// The member's time zone at the time, e.g. `America/Toronto`.
    pub timezone: Option<String>,
    /// Total output, in joules (Peloton's apps show it in kilojoules).
    pub total_work: Option<f64>,
    /// Estimated calories.
    pub calories: Option<f64>,
    /// Whether `total_work` was a personal record for this class length.
    pub is_total_work_personal_record: Option<bool>,
    /// Whether the workout has cadence, resistance and output data.
    pub has_pedaling_metrics: Option<bool>,
    /// The class the workout followed, when requested with the workout.
    pub ride: Option<Ride>,
    /// Fields spinstack does not model.
    #[serde(flatten)]
    pub extra: Unmodelled,
}

impl Extra for WorkoutPage {
    const NAME: &'static str = "WorkoutPage";
    fn extra(&self) -> &Map<String, Value> {
        &self.extra
    }
    fn log_nested(&self) {
        self.workouts.iter().for_each(log_unmodelled);
    }
}

impl Extra for Workout {
    const NAME: &'static str = "Workout";
    fn extra(&self) -> &Map<String, Value> {
        &self.extra
    }
    fn log_nested(&self) {
        if let Some(ride) = &self.ride {
            log_unmodelled(ride);
        }
    }
}

impl Client {
    /// A page of the member's workouts, newest first, each with its class
    /// and instructor.
    ///
    /// Pages count from 0. Ask for the next page while
    /// [`WorkoutPage::show_next`] is true.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`], and [`Error::Decode`] if a workout or its
    /// class lacks a valid id.
    pub async fn workouts(&self, page: u32, limit: u32) -> Result<WorkoutPage, Error> {
        let user = self.user_id().await?;
        let url = self.api_url(&format!("/api/user/{user}/workouts"))?;
        let (page, limit) = (page.to_string(), limit.to_string());
        let query = [JOINS, ("page", page.as_str()), ("limit", limit.as_str())];
        decode::typed(&self.get(&url, &query).await?)
    }

    /// One workout, with its class and instructor.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if there is no such workout for this account;
    /// otherwise as [`Client::workouts`].
    pub async fn workout(&self, id: &WorkoutId) -> Result<Workout, Error> {
        let url = self.api_url(&format!("/api/workout/{id}"))?;
        decode::typed(&self.get(&url, &[JOINS]).await?)
    }
}
