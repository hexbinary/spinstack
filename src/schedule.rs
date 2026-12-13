//! The schedule: classes the member has put on their calendar.
//!
//! Peloton accepts on-demand classes up to about two weeks ahead. Every
//! write is read back (ADR-0001 §7), and a refusal the gateway encodes as
//! an error type (`CannotScheduleClassError`,
//! `ScheduledClassDoesNotExistError`) is [`Error::Refused`], never success.

use std::fmt;

use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::json;

use crate::Error;
use crate::client::Client;
use crate::client::graphql::Member;
use crate::ids::{ClassToken, RideId};

const SCHEDULED_CLASS: &str = "ScheduledClass";
const SCHEDULED_CLASS_FIELDS: &str = "... on ScheduledClass { id scheduledStartTime \
     scheduledEndTime scheduleSource isScheduled joinToken pelotonClass { id } }";

/// How far either side of an item's start time the read-back looks.
const READ_BACK_MARGIN: SignedDuration = SignedDuration::from_hours(1);

/// A scheduled item's own id. It is not the class's token: Peloton issues
/// one per calendar entry, and [`Client::unschedule`] takes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct ScheduledItemId(String);

impl ScheduledItemId {
    /// The id as Peloton sent it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ScheduledItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A class on the member's calendar.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ScheduledClass {
    /// This calendar entry's id.
    pub id: ScheduledItemId,
    /// When the class is scheduled to start.
    pub scheduled_start_time: Option<Timestamp>,
    /// When it is scheduled to end.
    pub scheduled_end_time: Option<Timestamp>,
    /// Who put it there, as Peloton names it.
    pub schedule_source: Option<String>,
    /// Whether it is still scheduled.
    pub is_scheduled: Option<bool>,
    /// The class's token, as sent with the entry.
    pub join_token: Option<String>,
    /// The class, as the gateway names it.
    pub peloton_class: Option<ScheduledClassRef>,
}

/// The class a calendar entry is for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ScheduledClassRef {
    /// The class's token.
    pub id: Option<String>,
}

impl ScheduledClass {
    /// The class this entry is for, when one of its tokens parses.
    #[must_use]
    pub fn class_token(&self) -> Option<ClassToken> {
        let from_class = self.peloton_class.as_ref().and_then(|c| c.id.as_deref());
        [from_class, self.join_token.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|token| token.parse().ok())
    }

    /// The id of the class this entry is for, when it can be read.
    #[must_use]
    pub fn ride_id(&self) -> Option<RideId> {
        self.class_token().map(|token| token.ride_id().clone())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewData {
    user_scheduled_items_list: Member,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemList {
    #[serde(default)]
    your_schedule_items: Vec<Member>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddData {
    add_class_to_schedule: Member,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveData {
    remove_class_from_schedule: Member,
}

impl Client {
    /// The classes scheduled between `from` and `to`.
    ///
    /// Calendar entries other than classes (Peloton has other kinds) are
    /// left out.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] if the gateway answers with an error type;
    /// [`Error::GraphQl`] if it answers with errors; otherwise as
    /// [`Client::get_json`].
    pub async fn schedule(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<Vec<ScheduledClass>, Error> {
        let document = format!(
            "query UserScheduledItemsList($startTime: DateTime!, $endTime: DateTime!) \
             {{ userScheduledItemsList(startTime: $startTime, endTime: $endTime) {{ __typename \
             ... on YourScheduleItemList {{ yourScheduleItems {{ __typename \
             {SCHEDULED_CLASS_FIELDS} }} }} }} }}"
        );
        let variables = json!({ "startTime": from.to_string(), "endTime": to.to_string() });
        let data: ViewData = self
            .graphql("UserScheduledItemsList", &document, variables)
            .await?;
        let list: ItemList = data
            .user_scheduled_items_list
            .expect("YourScheduleItemList", "data.userScheduledItemsList")?;
        list.your_schedule_items
            .into_iter()
            .filter(|item| item.typename == SCHEDULED_CLASS)
            .enumerate()
            .map(|(i, item)| {
                item.expect(
                    SCHEDULED_CLASS,
                    &format!("data.userScheduledItemsList.yourScheduleItems[{i}]"),
                )
            })
            .collect()
    }

    /// Puts `class` on the calendar at `start`, and checks that the
    /// calendar shows it. Returns the entry as read back.
    ///
    /// # Errors
    ///
    /// - [`Error::Refused`]: Peloton declined, e.g.
    ///   `CannotScheduleClassError` for a time outside its window.
    /// - [`Error::NotReflected`]: Peloton said yes, but the calendar does
    ///   not show the entry.
    /// - Otherwise as [`Client::schedule`].
    pub async fn schedule_class(
        &self,
        class: &ClassToken,
        start: Timestamp,
    ) -> Result<ScheduledClass, Error> {
        let document = format!(
            "mutation AddClassToSchedule($input: ScheduledClassInput!) \
             {{ addClassToSchedule(scheduledClassInput: $input) {{ __typename \
             {SCHEDULED_CLASS_FIELDS} }} }}"
        );
        let variables = json!({
            "input": { "id": class.as_str(), "scheduledStartTime": start.to_string() }
        });
        let data: AddData = self
            .graphql("AddClassToSchedule", &document, variables)
            .await?;
        let added: ScheduledClass = data
            .add_class_to_schedule
            .expect(SCHEDULED_CLASS, "data.addClassToSchedule")?;

        let around = window(start)?;
        let found = self.schedule(around.0, around.1).await?;
        found
            .into_iter()
            .find(|item| item.id == added.id && item.is_scheduled != Some(false))
            .ok_or_else(|| Error::NotReflected {
                expected: format!("{} scheduled at {start}", class.ride_id()),
                found: "no such entry on the calendar".to_owned(),
            })
    }

    /// Takes `item` off the calendar, and checks that it is gone.
    ///
    /// # Errors
    ///
    /// - [`Error::Refused`]: Peloton declined, e.g.
    ///   `ScheduledClassDoesNotExistError` for an entry already gone.
    /// - [`Error::NotReflected`]: Peloton said yes, but the entry is still
    ///   on the calendar.
    /// - Otherwise as [`Client::schedule`].
    pub async fn unschedule(&self, item: &ScheduledClass) -> Result<(), Error> {
        let document = format!(
            "mutation RemoveClassFromSchedule($id: String!) \
             {{ removeClassFromSchedule(scheduledClassId: $id) {{ __typename \
             {SCHEDULED_CLASS_FIELDS} }} }}"
        );
        let data: RemoveData = self
            .graphql(
                "RemoveClassFromSchedule",
                &document,
                json!({ "id": item.id.as_str() }),
            )
            .await?;
        let _: ScheduledClass = data
            .remove_class_from_schedule
            .expect(SCHEDULED_CLASS, "data.removeClassFromSchedule")?;

        // Without a start time, look from a day back to the end of
        // Peloton's two-week window.
        let around = if let Some(start) = item.scheduled_start_time {
            window(start)?
        } else {
            let now = Timestamp::now();
            (
                shift(now, -SignedDuration::from_hours(24))?,
                shift(now, SignedDuration::from_hours(15 * 24))?,
            )
        };
        let still_there = self
            .schedule(around.0, around.1)
            .await?
            .into_iter()
            .any(|entry| entry.id == item.id && entry.is_scheduled != Some(false));
        if still_there {
            Err(Error::NotReflected {
                expected: "the entry gone from the calendar".to_owned(),
                found: "it is still scheduled".to_owned(),
            })
        } else {
            Ok(())
        }
    }
}

/// The read-back window around `start`.
fn window(start: Timestamp) -> Result<(Timestamp, Timestamp), Error> {
    Ok((
        shift(start, -READ_BACK_MARGIN)?,
        shift(start, READ_BACK_MARGIN)?,
    ))
}

fn shift(at: Timestamp, by: SignedDuration) -> Result<Timestamp, Error> {
    at.checked_add(by).map_err(|_| Error::InvalidRequest {
        reason: "time out of range",
    })
}
