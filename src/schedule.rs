//! The schedule: classes the member has put on their calendar.
//!
//! Peloton accepts on-demand classes up to about two weeks ahead. Every
//! write is read back (ADR-0001 §7), and a refusal the gateway encodes as
//! an error type (`CannotScheduleClassError`,
//! `ScheduledClassDoesNotExistError`) is [`Error::Refused`], never success.

use std::fmt;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Error;
use crate::client::Client;
use crate::client::graphql::Member;
use crate::ids::{ClassToken, RideId};

const SCHEDULED_CLASS: &str = "ScheduledClass";
const DOES_NOT_EXIST: &str = "ScheduledClassDoesNotExistError";
const SCHEDULED_CLASS_FIELDS: &str = "... on ScheduledClass { id scheduledStartTime \
     scheduledEndTime scheduleSource isScheduled joinToken pelotonClass { id } }";

/// How far either side of an item's start time the read-back looks.
const READ_BACK_MARGIN: SignedDuration = SignedDuration::from_hours(1);

/// A scheduled item's own id. It is not the class's token: Peloton issues
/// one per calendar entry, and [`Client::unschedule`] takes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ScheduledItemId(String);

impl ScheduledItemId {
    /// An id from elsewhere, e.g. one printed earlier by a program that
    /// read the schedule. Not checked: Peloton's ids are opaque, and an
    /// unknown one reads back as not found.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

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

/// An entry on the member's calendar. Serialized with an `entry` field
/// naming the variant: `"class"` or `"other"`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "entry", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScheduleEntry {
    /// A scheduled on-demand class.
    Class(ScheduledClass),
    /// Another kind of entry, by the gateway's type name. spinstack reads
    /// no details for these.
    Other {
        /// The gateway's type name for it.
        kind: String,
    },
}

/// A class on the member's calendar.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all(deserialize = "camelCase"))]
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
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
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

    /// Whether the entry is still scheduled and starts at `start`, to the
    /// second (the gateway keeps whole seconds).
    fn is_scheduled_at(&self, start: Timestamp) -> bool {
        self.is_scheduled != Some(false)
            && self
                .scheduled_start_time
                .is_some_and(|at| at.as_second() == start.as_second())
    }

    /// The id of the class this entry is for, when it can be read.
    #[must_use]
    pub fn ride_id(&self) -> Option<RideId> {
        self.class_token().map(|token| token.ride_id().clone())
    }
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct ViewData {
    user_scheduled_items_list: Member,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct ItemList {
    #[serde(default)]
    your_schedule_items: Vec<Member>,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct AddData {
    add_class_to_schedule: Member,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct LookupData {
    scheduled_class: Member,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct RescheduleData {
    reschedule_class: Member,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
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
        Ok(self
            .schedule_entries(from, to)
            .await?
            .into_iter()
            .filter_map(|entry| match entry {
                ScheduleEntry::Class(class) => Some(class),
                ScheduleEntry::Other { .. } => None,
            })
            .collect())
    }

    /// Everything on the calendar between `from` and `to`: scheduled
    /// classes, and other kinds of entry by their type name.
    ///
    /// # Errors
    ///
    /// As [`Client::schedule`].
    pub async fn schedule_entries(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<Vec<ScheduleEntry>, Error> {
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
            .enumerate()
            .map(|(i, item)| {
                if item.typename == SCHEDULED_CLASS {
                    item.expect(
                        SCHEDULED_CLASS,
                        &format!("data.userScheduledItemsList.yourScheduleItems[{i}]"),
                    )
                    .map(ScheduleEntry::Class)
                } else {
                    Ok(ScheduleEntry::Other {
                        kind: item.typename,
                    })
                }
            })
            .collect()
    }

    /// The scheduled class with this id, if it is still on the calendar.
    /// One request, by the entry's id.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] if the gateway answers with an error type other
    /// than "does not exist"; otherwise as [`Client::schedule`].
    pub async fn scheduled_class(
        &self,
        id: &ScheduledItemId,
    ) -> Result<Option<ScheduledClass>, Error> {
        let document = format!(
            "query ScheduledClass($id: String!) {{ scheduledClass(scheduledClassId: $id) \
             {{ __typename {SCHEDULED_CLASS_FIELDS} }} }}"
        );
        let data: LookupData = self
            .graphql("ScheduledClass", &document, json!({ "id": id.as_str() }))
            .await?;
        if data.scheduled_class.typename == DOES_NOT_EXIST {
            return Ok(None);
        }
        let class: ScheduledClass = data
            .scheduled_class
            .expect(SCHEDULED_CLASS, "data.scheduledClass")?;
        Ok((class.is_scheduled != Some(false)).then_some(class))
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
            .find(|item| item.id == added.id && item.is_scheduled_at(start))
            .ok_or_else(|| Error::NotReflected {
                expected: format!("{} scheduled at {start}", class.ride_id()),
                found: "no such entry at that time on the calendar".to_owned(),
            })
    }

    /// Moves `item` to start at `start`, and checks the calendar: the moved
    /// entry is there at the new time, and the old entry is gone. Returns
    /// the moved entry as read back.
    ///
    /// Peloton gives a moved entry a new id; use the returned entry from
    /// here on.
    ///
    /// # Errors
    ///
    /// - [`Error::Refused`]: Peloton declined, e.g.
    ///   `CannotScheduleClassError` for a time outside its window, or
    ///   `ScheduledClassDoesNotExistError` for an entry already gone.
    /// - [`Error::NotReflected`]: Peloton said yes, but the calendar does
    ///   not show the move.
    /// - Otherwise as [`Client::schedule`].
    pub async fn reschedule(
        &self,
        item: &ScheduledClass,
        start: Timestamp,
    ) -> Result<ScheduledClass, Error> {
        let document = format!(
            "mutation RescheduleClass($input: RescheduleClassInput!) \
             {{ rescheduleClass(rescheduleClassInput: $input) {{ __typename \
             {SCHEDULED_CLASS_FIELDS} }} }}"
        );
        let variables = json!({
            "input": { "id": item.id.as_str(), "scheduledStartTime": start.to_string() }
        });
        let data: RescheduleData = self
            .graphql("RescheduleClass", &document, variables)
            .await?;
        let moved: ScheduledClass = data
            .reschedule_class
            .expect(SCHEDULED_CLASS, "data.rescheduleClass")?;

        let around = window(start)?;
        let found = self
            .schedule(around.0, around.1)
            .await?
            .into_iter()
            // The time is the evidence, not the id: a move the gateway
            // ignored can come back under the same id, and the old entry
            // can sit inside the read-back window.
            .find(|entry| entry.id == moved.id && entry.is_scheduled_at(start))
            .ok_or_else(|| Error::NotReflected {
                expected: format!("the entry moved to {start}"),
                found: "no such entry at the new time".to_owned(),
            })?;
        if moved.id != item.id {
            let before = match item.scheduled_start_time {
                Some(old) => window(old)?,
                None => upcoming()?,
            };
            let old_still_there = self
                .schedule(before.0, before.1)
                .await?
                .into_iter()
                .any(|entry| entry.id == item.id && entry.is_scheduled != Some(false));
            if old_still_there {
                return Err(Error::NotReflected {
                    expected: "the old entry gone after the move".to_owned(),
                    found: "it is still scheduled".to_owned(),
                });
            }
        }
        Ok(found)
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

        let around = match item.scheduled_start_time {
            Some(start) => window(start)?,
            None => upcoming()?,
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

/// A day ago to the end of Peloton's two-week window.
fn upcoming() -> Result<(Timestamp, Timestamp), Error> {
    let now = Timestamp::now();
    Ok((
        shift(now, -SignedDuration::from_hours(24))?,
        shift(now, SignedDuration::from_hours(15 * 24))?,
    ))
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
