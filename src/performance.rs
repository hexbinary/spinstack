//! A workout's performance graph: its metrics sampled over time, totals,
//! averages, the class's segments and its targets.

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::client::Client;
use crate::decode::{self, impl_extra};
use crate::ids::WorkoutId;
use crate::unmodelled::Unmodelled;

/// A workout's metrics over time, from `/api/workout/{id}/performance_graph`.
///
/// Each [`Metric`]'s `values` line up with
/// [`seconds_since_pedaling_start`](Self::seconds_since_pedaling_start):
/// sample `i` was taken that many seconds into the class.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct PerformanceGraph {
    /// The workout's length in seconds.
    pub duration: Option<u64>,
    /// When each sample was taken, in seconds from the start of the class.
    #[serde(default)]
    pub seconds_since_pedaling_start: Vec<u64>,
    /// The sampled metrics: `output`, `cadence`, `resistance`, `speed`,
    /// `heart_rate`, ... as the workout recorded them.
    #[serde(default)]
    pub metrics: Vec<Metric>,
    /// Totals, e.g. `total_output`, `distance`, `calories`.
    #[serde(default)]
    pub summaries: Vec<Summary>,
    /// Averages, e.g. `avg_output`, `avg_cadence`.
    #[serde(default)]
    pub average_summaries: Vec<Summary>,
    /// The class's segments (warm-up, main set, cool-down, ...).
    #[serde(default, rename(deserialize = "segment_list"))]
    pub segments: Vec<Segment>,
    /// The class's targets (cadence and resistance ranges, power zones),
    /// for classes that set them.
    pub target_metrics_performance_data: Option<TargetMetricsData>,
    /// Fields spinstack does not model (splits, muscle groups, heart-rate
    /// zone durations, location data, ...).
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

impl PerformanceGraph {
    /// The metric with this slug, e.g. `"output"`.
    #[must_use]
    pub fn metric(&self, slug: &str) -> Option<&Metric> {
        self.metrics.iter().find(|metric| metric.slug == slug)
    }
}

/// One metric sampled over the workout.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Metric {
    /// Its identifier, e.g. `output`, `heart_rate`.
    pub slug: String,
    /// Its name as displayed, e.g. `Output`.
    pub display_name: Option<String>,
    /// Its unit as displayed, e.g. `watts`, `bpm`, `mph`.
    pub display_unit: Option<String>,
    /// The workout's average.
    pub average_value: Option<f64>,
    /// The workout's maximum.
    pub max_value: Option<f64>,
    /// The samples; `None` where the device recorded nothing (a heart-rate
    /// strap dropping out).
    #[serde(default)]
    pub values: Vec<Option<f64>>,
    /// Fields spinstack does not model (heart-rate zones, alternatives
    /// such as pace for speed, ...).
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A total or an average over the workout.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Summary {
    /// Its identifier, e.g. `total_output`, `avg_cadence`.
    pub slug: String,
    /// Its name as displayed.
    pub display_name: Option<String>,
    /// Its unit as displayed, e.g. `kj`, `mi`, `kcal`.
    pub display_unit: Option<String>,
    /// The value, in `display_unit`.
    pub value: Option<f64>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A part of the class, such as the warm-up.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Segment {
    /// Its name, e.g. `Warm Up`.
    pub name: Option<String>,
    /// When it starts, in seconds from the start of the class.
    pub start_time_offset: Option<u64>,
    /// How long it lasts, in seconds.
    pub length: Option<u64>,
    /// Its planned intensity, in METs.
    pub intensity_in_mets: Option<f64>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The targets a class sets, and how long the member spent in them.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct TargetMetricsData {
    /// The targets, one entry per stretch of the class.
    #[serde(default)]
    pub target_metrics: Vec<Target>,
    /// Fields spinstack does not model (time in each target, ...).
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The target ranges for one stretch of the class.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Target {
    /// Where the stretch begins and ends.
    pub offsets: Option<Offsets>,
    /// The kind of stretch, as Peloton names it.
    pub segment_type: Option<String>,
    /// A range per metric, e.g. cadence 80 to 90.
    #[serde(default)]
    pub metrics: Vec<TargetRange>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// Where a stretch of the class begins and ends, in seconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Offsets {
    /// Its first second.
    pub start: u64,
    /// Its last second.
    pub end: u64,
}

/// A target range for one metric.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct TargetRange {
    /// The metric, e.g. `cadence`, `resistance`, `power_zone`.
    pub name: String,
    /// The bottom of the range.
    pub lower: Option<f64>,
    /// The top of the range.
    pub upper: Option<f64>,
}

impl_extra!(
    PerformanceGraph,
    metrics,
    summaries,
    segments,
    target_metrics_performance_data
);
impl_extra!(Metric);
impl_extra!(Summary);
impl_extra!(Segment);
impl_extra!(TargetMetricsData, target_metrics);
impl_extra!(Target);

impl Client {
    /// One of the member's workouts' performance graph, with a sample
    /// every `every_n` seconds (1 for every second Peloton recorded).
    ///
    /// The workout's owner is checked first (one extra request): only the
    /// logged-in member's own workouts are read.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidRequest`]: `every_n` is 0.
    /// - [`Error::NotFound`]: there is no such workout for this account,
    ///   including one that belongs to another member.
    /// - Otherwise as [`Client::get_json`], and [`Error::Decode`] if a
    ///   metric or summary has no slug.
    pub async fn performance_graph(
        &self,
        workout: &WorkoutId,
        every_n: u32,
    ) -> Result<PerformanceGraph, Error> {
        if every_n == 0 {
            return Err(Error::InvalidRequest {
                reason: "every_n must be at least 1",
            });
        }
        self.ensure_own_workout(workout).await?;
        let url = self.api_url(&format!("/api/workout/{workout}/performance_graph"))?;
        let every_n = every_n.to_string();
        decode::typed(&self.get(&url, &[("every_n", every_n.as_str())]).await?)
    }
}
