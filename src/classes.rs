//! Peloton's on-demand class library: searching it, a class's details, the
//! instructors and the filters the library offers.
//!
//! Peloton calls every class a "ride", whatever its discipline; spinstack
//! keeps the name in [`Ride`] and [`RideId`] so it matches the API.

use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};

use crate::Error;
use crate::client::Client;
use crate::decode::{self, impl_extra};
use crate::ids::{ClassToken, RideId};
use crate::performance::{Offsets, TargetMetricsData};
use crate::time::optional_epoch_seconds;
use crate::unmodelled::Unmodelled;

/// A class in Peloton's library.
///
/// Workouts without a class, such as a free ride, point at a placeholder
/// class.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Ride {
    /// The class's id.
    pub id: RideId,
    /// The title, e.g. `30 min Power Zone Ride`.
    pub title: Option<String>,
    /// The class description.
    pub description: Option<String>,
    /// `cycling`, `running`, ... as Peloton names it.
    pub fitness_discipline: Option<String>,
    /// Length in seconds.
    pub duration: Option<u64>,
    /// Seconds from the start of the video to the start of the class.
    pub pedaling_start_offset: Option<u64>,
    /// When the class first aired.
    #[serde(default, deserialize_with = "optional_epoch_seconds")]
    pub original_air_time: Option<Timestamp>,
    /// Peloton's estimate of the difficulty, out of 10.
    pub difficulty_estimate: Option<f64>,
    /// The class types it belongs to (see [`ClassFilters`]).
    #[serde(default)]
    pub class_type_ids: Vec<String>,
    /// Whether the member has bookmarked it.
    pub is_favorite: Option<bool>,
    /// The instructor's id.
    pub instructor_id: Option<String>,
    /// The instructor, when requested with the class. In a [`ClassPage`]
    /// it is `None`: use [`ClassPage::instructor_of`].
    pub instructor: Option<Instructor>,
    /// The tokens that name this class to the Stack and the schedule.
    pub join_tokens: Option<JoinTokens>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

impl Ride {
    /// The token that names this class to the Stack and the schedule.
    ///
    /// Peloton's own on-demand join token when the class came with one that
    /// parses and names this class; otherwise one built from the id with
    /// [`ClassToken::from_ride`].
    #[must_use]
    pub fn class_token(&self) -> ClassToken {
        self.join_tokens
            .as_ref()
            .and_then(|tokens| tokens.on_demand.as_deref())
            .and_then(|token| token.parse::<ClassToken>().ok())
            .filter(|token| token.ride_id() == &self.id)
            .unwrap_or_else(|| ClassToken::from_ride(&self.id))
    }
}

/// The tokens Peloton attaches to a class.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct JoinTokens {
    /// The on-demand join token, as Peloton sent it.
    pub on_demand: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A Peloton instructor.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Instructor {
    /// The instructor's id.
    pub id: String,
    /// Full name, as displayed.
    pub name: Option<String>,
    /// The disciplines they teach.
    #[serde(default)]
    pub fitness_disciplines: Vec<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// How to order a class search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ClassSort {
    /// By when the class first aired.
    #[default]
    AirTime,
    /// By difficulty.
    Difficulty,
    /// By how many members have taken it.
    Popularity,
    /// By rating.
    TopRated,
    /// By what is popular now.
    Trending,
}

impl ClassSort {
    fn as_param(self) -> &'static str {
        match self {
            Self::AirTime => "original_air_time",
            Self::Difficulty => "difficulty",
            Self::Popularity => "popularity",
            Self::TopRated => "top_rated",
            Self::Trending => "trending",
        }
    }
}

/// A search of the class library. Start with [`ClassQuery::new`]; every
/// other filter is optional.
#[derive(Debug, Clone)]
pub struct ClassQuery {
    discipline: String,
    duration: Option<Duration>,
    instructor_id: Option<String>,
    class_type_id: Option<String>,
    favorites_only: bool,
    sort: ClassSort,
    descending: bool,
    page: u32,
    limit: u32,
}

impl ClassQuery {
    /// Classes in one discipline (Peloton's browse category), e.g.
    /// `cycling`, newest first, 50 to a page.
    #[must_use]
    pub fn new(discipline: impl Into<String>) -> Self {
        Self {
            discipline: discipline.into(),
            duration: None,
            instructor_id: None,
            class_type_id: None,
            favorites_only: false,
            sort: ClassSort::AirTime,
            descending: true,
            page: 0,
            limit: 50,
        }
    }

    /// Only classes of this length (Peloton's lengths are whole minutes:
    /// 5, 10, 15, 20, 30, 45, 60, 75, 90).
    #[must_use]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }

    /// Only this instructor's classes.
    #[must_use]
    pub fn instructor(mut self, instructor_id: impl Into<String>) -> Self {
        self.instructor_id = Some(instructor_id.into());
        self
    }

    /// Only classes of this class type (see [`ClassFilters`]).
    #[must_use]
    pub fn class_type(mut self, class_type_id: impl Into<String>) -> Self {
        self.class_type_id = Some(class_type_id.into());
        self
    }

    /// Only classes the member has bookmarked.
    #[must_use]
    pub fn favorites_only(mut self) -> Self {
        self.favorites_only = true;
        self
    }

    /// The order, and whether it runs high to low (the default).
    #[must_use]
    pub fn sort(mut self, sort: ClassSort, descending: bool) -> Self {
        self.sort = sort;
        self.descending = descending;
        self
    }

    /// Which page, from 0, and how many classes to a page.
    #[must_use]
    pub fn page(mut self, page: u32, limit: u32) -> Self {
        self.page = page;
        self.limit = limit;
        self
    }

    fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = vec![
            ("browse_category", self.discipline.clone()),
            ("content_format", "audio,video".to_owned()),
            ("sort_by", self.sort.as_param().to_owned()),
            ("desc", self.descending.to_string()),
            ("page", self.page.to_string()),
            ("limit", self.limit.to_string()),
        ];
        if let Some(duration) = self.duration {
            params.push(("duration", duration.as_secs().to_string()));
        }
        if let Some(id) = &self.instructor_id {
            params.push(("instructor_id", id.clone()));
        }
        if let Some(id) = &self.class_type_id {
            params.push(("class_type_id", id.clone()));
        }
        if self.favorites_only {
            params.push(("is_favorite_ride", "true".to_owned()));
        }
        params
    }
}

/// One page of a class search.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ClassPage {
    /// The classes on this page.
    #[serde(rename(deserialize = "data"))]
    pub rides: Vec<Ride>,
    /// The instructors of the classes on this page.
    #[serde(default)]
    pub instructors: Vec<Instructor>,
    /// This page's number, from 0.
    pub page: Option<u32>,
    /// How many pages the search has at this page size.
    pub page_count: Option<u32>,
    /// How many classes match.
    pub total: Option<u64>,
    /// Whether a later page exists.
    #[serde(default)]
    pub show_next: bool,
    /// The library's browse categories (`cycling`, `yoga`, ...), the values
    /// [`ClassQuery::new`] takes.
    #[serde(default)]
    pub browse_categories: Vec<BrowseCategory>,
    /// Every class type, across disciplines.
    #[serde(default)]
    pub class_types: Vec<ClassType>,
    /// The fitness disciplines.
    #[serde(default)]
    pub fitness_disciplines: Vec<Discipline>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A browse category of the class library.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct BrowseCategory {
    /// Its id.
    pub id: String,
    /// The slug a search takes, e.g. `cycling`.
    pub slug: String,
    /// Its name as displayed.
    pub name: Option<String>,
    /// Its position in Peloton's menus.
    pub list_order: Option<i64>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A fitness discipline.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Discipline {
    /// Its id, e.g. `cycling`.
    pub id: String,
    /// Its name as displayed.
    pub name: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

impl ClassPage {
    /// The instructor of `ride`, from this page's instructors.
    #[must_use]
    pub fn instructor_of(&self, ride: &Ride) -> Option<&Instructor> {
        let id = ride.instructor_id.as_deref()?;
        self.instructors
            .iter()
            .find(|instructor| instructor.id == id)
    }
}

/// A class in full, from `/api/ride/{id}/details`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ClassDetails {
    /// The class, with its instructor.
    pub ride: Ride,
    /// Its class types, with names.
    #[serde(default)]
    pub class_types: Vec<ClassType>,
    /// Whether it is a Power Zone class.
    pub is_power_zone_class: Option<bool>,
    /// Whether it is an FTP test.
    pub is_ftp_test: Option<bool>,
    /// The instructor's cadence and resistance calls, for classes that have
    /// them.
    #[serde(default)]
    pub instructor_cues: Vec<InstructorCue>,
    /// The class's targets, for classes that set them.
    pub target_metrics_data: Option<TargetMetricsData>,
    /// Fields spinstack does not model (segments and movements, related
    /// classes, averages, the playlist, ...).
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A class type: a kind of class within a discipline.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ClassType {
    /// Its id, as [`ClassQuery::class_type`] takes it.
    pub id: String,
    /// Its name, e.g. `Power Zone`.
    pub name: Option<String>,
    /// The discipline it belongs to.
    pub fitness_discipline: Option<String>,
    /// Whether Peloton still uses it.
    pub is_active: Option<bool>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The instructor's call for one stretch of a class.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct InstructorCue {
    /// Where the stretch begins and ends.
    pub offsets: Option<Offsets>,
    /// The cadence range called, in rpm.
    pub cadence_range: Option<CueRange>,
    /// The resistance range called, in percent.
    pub resistance_range: Option<CueRange>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A range the instructor calls.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct CueRange {
    /// The bottom of the range.
    pub lower: Option<f64>,
    /// The top of the range.
    pub upper: Option<f64>,
}

/// The filters and sorts the library offers for a discipline.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ClassFilters {
    /// The filters, e.g. instructor, class type, length.
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// The orders a search can take.
    #[serde(default)]
    pub sorts: Vec<SortOption>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// One filter and the values it takes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Filter {
    /// Its query parameter, e.g. `instructor_id`, `class_type_id`.
    pub name: String,
    /// Its name as displayed.
    pub display_name: Option<String>,
    /// Peloton's kind of filter control.
    #[serde(rename(deserialize = "type"))]
    pub kind: Option<String>,
    /// The values it takes.
    #[serde(default)]
    pub values: Vec<FilterValue>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A value a filter takes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct FilterValue {
    /// The value to send, as text (numbers included).
    #[serde(deserialize_with = "string_or_number")]
    pub value: String,
    /// Its name as displayed.
    pub display_name: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// An order a search can take.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct SortOption {
    /// Its identifier.
    pub slug: String,
    /// Its name as displayed.
    pub display_name: Option<String>,
    /// The sort parameter and direction it stands for.
    pub value: Option<SortValue>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// The parameters behind a [`SortOption`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct SortValue {
    /// The `sort_by` value.
    pub sort: String,
    /// Whether it runs high to low.
    pub desc: bool,
}

/// The library's vocabulary, from `/api/ride/metadata_mappings`: every
/// class type, piece of equipment, difficulty level and so on, with ids
/// and display names. Includes instructors who no longer teach.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct LibraryMetadata {
    /// Every class type.
    #[serde(default)]
    pub class_types: Vec<ClassType>,
    /// Every instructor, past ones included.
    #[serde(default)]
    pub instructors: Vec<Instructor>,
    /// The fitness disciplines.
    #[serde(default)]
    pub fitness_disciplines: Vec<Discipline>,
    /// Equipment classes call for.
    #[serde(default)]
    pub equipment: Vec<Equipment>,
    /// Difficulty levels.
    #[serde(default)]
    pub difficulty_levels: Vec<Label>,
    /// Content formats, e.g. audio and video.
    #[serde(default)]
    pub content_formats: Vec<Label>,
    /// Class languages.
    #[serde(default)]
    pub locales: Vec<Label>,
    /// Display names for Peloton's device types (a workout's `device_type`).
    #[serde(default)]
    pub device_type_display_names: Vec<Label>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A piece of equipment.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Equipment {
    /// Its id.
    pub id: String,
    /// Its identifier, e.g. `dumbbells`.
    pub slug: Option<String>,
    /// Its name as displayed.
    pub name: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

/// A value and its display name. Peloton keys these lists differently
/// (`id`, `slug`, `locale`, `device_type`); `key` is whichever it sent.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Label {
    /// The value, e.g. `beginner`, `en-US`, `home_bike_v1`.
    #[serde(alias = "id", alias = "slug", alias = "locale", alias = "device_type")]
    pub key: String,
    /// Its name as displayed.
    pub display_name: Option<String>,
    /// Fields spinstack does not model.
    #[serde(flatten, skip_serializing)]
    pub extra: Unmodelled,
}

#[derive(Deserialize)]
struct BrowseCategories {
    #[serde(default)]
    browse_categories: Vec<BrowseCategory>,
    #[serde(flatten)]
    extra: Unmodelled,
}

/// One page of instructors.
#[derive(Deserialize)]
struct InstructorPage {
    data: Vec<Instructor>,
    #[serde(default)]
    show_next: bool,
    #[serde(flatten)]
    extra: Unmodelled,
}

fn string_or_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Text {
        String(String),
        Number(serde_json::Number),
    }
    Ok(match Text::deserialize(deserializer)? {
        Text::String(text) => text,
        Text::Number(number) => number.to_string(),
    })
}

impl_extra!(Ride, instructor, join_tokens);
impl_extra!(JoinTokens);
impl_extra!(Instructor);
impl_extra!(
    ClassPage,
    rides,
    instructors,
    browse_categories,
    class_types,
    fitness_disciplines
);
impl_extra!(BrowseCategory);
impl_extra!(Discipline);
impl_extra!(ClassType);
impl_extra!(InstructorCue);
impl_extra!(ClassFilters, filters, sorts);
impl_extra!(Filter, values);
impl_extra!(FilterValue);
impl_extra!(SortOption);
impl_extra!(InstructorPage, data);
impl_extra!(
    LibraryMetadata,
    class_types,
    instructors,
    fitness_disciplines,
    equipment,
    difficulty_levels,
    content_formats,
    locales,
    device_type_display_names
);
impl_extra!(Equipment);
impl_extra!(Label);
impl_extra!(BrowseCategories, browse_categories);

impl decode::Extra for ClassDetails {
    const NAME: &'static str = "ClassDetails";
    fn extra(&self) -> &serde_json::Map<String, serde_json::Value> {
        &self.extra
    }
    fn log_nested(&self) {
        decode::log_unmodelled(&self.ride);
        self.class_types.iter().for_each(decode::log_unmodelled);
        self.instructor_cues.iter().for_each(decode::log_unmodelled);
        self.target_metrics_data
            .iter()
            .for_each(decode::log_unmodelled);
    }
}

/// Instructors fetched per request; more than Peloton has, so usually one
/// request.
const INSTRUCTOR_PAGE: u32 = 500;

impl Client {
    /// Searches the class library.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`], and [`Error::Decode`] if a class lacks a
    /// valid id.
    pub async fn classes(&self, query: &ClassQuery) -> Result<ClassPage, Error> {
        let url = self.api_url("/api/v2/ride/archived")?;
        let params = query.params();
        let params: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        decode::typed(&self.get(&url, &params).await?)
    }

    /// A class in full: its instructor, class types, cues and targets.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if there is no such class; otherwise as
    /// [`Client::classes`].
    pub async fn class_details(&self, ride: &RideId) -> Result<ClassDetails, Error> {
        let url = self.api_url(&format!("/api/ride/{ride}/details"))?;
        decode::typed(&self.get(&url, &[]).await?)
    }

    /// Every instructor.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`], and [`Error::Decode`] if an instructor has
    /// no id.
    pub async fn instructors(&self) -> Result<Vec<Instructor>, Error> {
        let url = self.api_url("/api/instructor")?;
        let limit = INSTRUCTOR_PAGE.to_string();
        let mut all = Vec::new();
        for page in 0.. {
            let page = page.to_string();
            let query = [("limit", limit.as_str()), ("page", page.as_str())];
            let batch: InstructorPage = decode::typed(&self.get(&url, &query).await?)?;
            let before = all.len();
            let more = batch.show_next;
            for instructor in batch.data {
                if !all.iter().any(|seen: &Instructor| seen.id == instructor.id) {
                    all.push(instructor);
                }
            }
            // A page that brings no one new ends it too: a server that
            // ignores `page` and keeps saying there is more would
            // otherwise be asked forever.
            if !more || all.len() == before {
                break;
            }
        }
        Ok(all)
    }

    /// The library's browse categories (`cycling`, `yoga`, ...): the values
    /// [`ClassQuery::new`] takes.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn browse_categories(&self) -> Result<Vec<BrowseCategory>, Error> {
        let url = self.api_url("/api/browse_categories")?;
        let all: BrowseCategories =
            decode::typed(&self.get(&url, &[("library_type", "on_demand")]).await?)?;
        Ok(all.browse_categories)
    }

    /// The library's vocabulary: class types, instructors (past ones too),
    /// equipment, difficulty levels, languages and other ids with their
    /// display names.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn library_metadata(&self) -> Result<LibraryMetadata, Error> {
        let url = self.api_url("/api/ride/metadata_mappings")?;
        decode::typed(&self.get(&url, &[]).await?)
    }

    /// The filters and sorts the library offers for `discipline`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`].
    pub async fn class_filters(&self, discipline: &str) -> Result<ClassFilters, Error> {
        let url = self.api_url("/api/ride/filters")?;
        let query = [
            ("library_type", "on_demand"),
            ("browse_category", discipline),
            ("include_icon_images", "false"),
        ];
        decode::typed(&self.get(&url, &query).await?)
    }
}
