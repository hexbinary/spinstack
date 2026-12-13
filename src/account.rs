//! The logged-in member's own account.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Error;
use crate::client::Client;
use crate::decode::{self, Extra, impl_extra};
use crate::ids::{UserId, WorkoutId};
use crate::unmodelled::Unmodelled;

/// The logged-in member, from `/api/me`.
///
/// Only the id is required. Peloton sends many more fields; those spinstack
/// does not model yet are in the `extra` field, as they came.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Me {
    /// The member's user id.
    pub id: UserId,
    /// The member's leaderboard name.
    pub username: Option<String>,
    /// Fields spinstack does not model, by name.
    #[serde(flatten, skip_serializing)]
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

/// The member's overview, from `/api/user/{id}/overview`: streaks,
/// personal records, and counts of workouts and achievements.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Overview {
    /// Current and best streaks.
    pub streaks: Option<Streaks>,
    /// Personal records, grouped (e.g. one group per class length).
    #[serde(default)]
    pub personal_records: Vec<RecordGroup>,
    /// Workouts by discipline.
    pub workout_counts: Option<WorkoutCounts>,
    /// Achievements earned, by kind.
    pub achievement_counts: Option<AchievementCounts>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The member's streaks.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Streaks {
    /// Days in a row with a workout, to today.
    pub current_daily: Option<u32>,
    /// Weeks in a row with a workout, to this week.
    pub current_weekly: Option<u32>,
    /// The longest weekly streak.
    pub best_weekly: Option<u32>,
    /// When the current daily streak began, as Peloton sends it.
    pub start_date_of_current_daily: Option<String>,
    /// When the current weekly streak began, as Peloton sends it.
    pub start_date_of_current_weekly: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A group of personal records, e.g. cycling.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct RecordGroup {
    /// Its identifier.
    pub slug: String,
    /// Its name as displayed.
    pub name: Option<String>,
    /// The records.
    #[serde(default)]
    pub records: Vec<PersonalRecord>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// One personal record.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct PersonalRecord {
    /// Its identifier, e.g. a class length.
    pub slug: String,
    /// Its name as displayed, e.g. `30 min`.
    pub name: Option<String>,
    /// The record, unrounded, in `unit`.
    pub raw_value: Option<f64>,
    /// The record as displayed (rounded).
    pub value: Option<f64>,
    /// Its unit as displayed, e.g. `kj`.
    pub unit: Option<String>,
    /// When it was set, as Peloton sends it.
    pub workout_date: Option<String>,
    /// The workout it was set in, as Peloton sends it.
    pub workout_id: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

impl PersonalRecord {
    /// The workout the record was set in, when its id is a valid one.
    #[must_use]
    pub fn workout(&self) -> Option<WorkoutId> {
        self.workout_id.as_deref()?.parse().ok()
    }
}

/// Workout counts by discipline.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct WorkoutCounts {
    /// All workouts.
    pub total_workouts: Option<u64>,
    /// Per discipline.
    #[serde(default)]
    pub workouts: Vec<WorkoutCount>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The workouts in one discipline.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct WorkoutCount {
    /// The discipline, e.g. `cycling`.
    pub slug: String,
    /// Its name as displayed.
    pub name: Option<String>,
    /// How many.
    pub count: Option<u64>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// Achievements earned, by kind.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct AchievementCounts {
    /// All achievements earned.
    pub total_count: Option<u64>,
    /// Per kind.
    #[serde(default)]
    pub achievements: Vec<Achievement>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A kind of achievement and how often the member earned it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Achievement {
    /// How many times.
    pub count: Option<u64>,
    /// The caption Peloton shows with it.
    pub caption: Option<String>,
    /// What the achievement is.
    pub template: AchievementTemplate,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// What an achievement is.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct AchievementTemplate {
    /// Its id.
    pub id: String,
    /// Its identifier, e.g. `century_club`.
    pub slug: Option<String>,
    /// Its name as displayed.
    pub name: Option<String>,
    /// What earns it.
    pub description: Option<String>,
    /// Its badge.
    pub image_url: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A category of achievements, from `/api/user/{id}/achievements`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct AchievementCategory {
    /// Its identifier.
    pub slug: String,
    /// Its name as displayed.
    pub name: Option<String>,
    /// The achievements in it, earned or not (`count` 0).
    #[serde(default)]
    pub achievements: Vec<Achievement>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

#[derive(Deserialize)]
struct AchievementCategories {
    #[serde(default)]
    categories: Vec<AchievementCategory>,
    #[serde(flatten)]
    extra: Unmodelled,
}

impl_extra!(
    Overview,
    streaks,
    personal_records,
    workout_counts,
    achievement_counts
);
impl_extra!(Streaks);
impl_extra!(RecordGroup, records);
impl_extra!(PersonalRecord);
impl_extra!(WorkoutCounts, workouts);
impl_extra!(WorkoutCount);
impl_extra!(AchievementCounts, achievements);
impl_extra!(AchievementCategory, achievements);
impl_extra!(AchievementCategories, categories);

impl Extra for Achievement {
    const NAME: &'static str = "Achievement";
    fn extra(&self) -> &Map<String, Value> {
        &self.extra
    }
    fn log_nested(&self) {
        decode::log_unmodelled(&self.template);
    }
}
impl_extra!(AchievementTemplate);

impl Client {
    /// The member's overview: streaks, personal records, workout and
    /// achievement counts.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn overview(&self) -> Result<Overview, Error> {
        let user = self.user_id().await?;
        let url = self.api_url(&format!("/api/user/{user}/overview"))?;
        decode::typed(&self.get(&url, &[]).await?)
    }

    /// The member's achievements, by category, each with how often it was
    /// earned.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn achievements(&self) -> Result<Vec<AchievementCategory>, Error> {
        let user = self.user_id().await?;
        let url = self.api_url(&format!("/api/user/{user}/achievements"))?;
        let all: AchievementCategories = decode::typed(&self.get(&url, &[]).await?)?;
        Ok(all.categories)
    }
}
