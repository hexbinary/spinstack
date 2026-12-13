//! The read commands: everything that looks and changes nothing. Each
//! goes through the cache by its group (ADR-0003 §8), except the Stack and
//! the schedule, which are always read fresh.

use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use spinstack::classes::ClassSort;
use spinstack::ids::{RideId, WorkoutId};
use spinstack::schedule::ScheduledItemId;
use spinstack::{ClassQuery, Client, ScheduledClass, Timestamp};

use crate::args::{
    ClassesCommand, InstructorsCommand, Paging, ScheduleCommand, SearchArgs, Sort, StackCommand,
    WorkoutsCommand,
};
use crate::cache::{Cache, Fetched, Group};
use crate::catalog;
use crate::fail::CliError;
use crate::output::Output;
use crate::view::{List, json};

/// What every read needs.
pub(crate) struct Ctx<'a> {
    pub(crate) client: &'a Client,
    pub(crate) cache: &'a Cache,
    pub(crate) out: &'a Output,
}

/// Always cache what was fetched.
fn always(_: &Value) -> bool {
    true
}

/// The older of two cache times; a fresh part makes the whole fresh only
/// if every part is.
fn oldest(a: Option<Timestamp>, b: Option<Timestamp>) -> Option<Timestamp> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (one, other) => one.or(other),
    }
}

fn items(value: &Value, key: &str) -> Vec<Value> {
    value[key].as_array().cloned().unwrap_or_default()
}

impl Ctx<'_> {
    /// `fetch`'s result through the cache, as JSON.
    async fn cached<T, F, Fut>(
        &self,
        group: Group,
        key: &str,
        fetch: F,
    ) -> Result<Fetched, CliError>
    where
        T: Serialize,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, spinstack::Error>>,
    {
        self.cache
            .get(group, key, always, || async { json(&fetch().await?) })
            .await
    }

    pub(crate) async fn me(&self) -> Result<(), CliError> {
        let got = self
            .cached(Group::Account, "me", || self.client.me())
            .await?;
        self.out.item(got.value, catalog::ME, got.cached_at)
    }

    pub(crate) async fn overview(&self) -> Result<(), CliError> {
        let got = self
            .cached(Group::Account, "overview", || self.client.overview())
            .await?;
        self.out.item(got.value, catalog::OVERVIEW, got.cached_at)
    }

    pub(crate) async fn achievements(&self, paging: &Paging) -> Result<(), CliError> {
        let got = self
            .cached(Group::Account, "achievements", || {
                self.client.achievements()
            })
            .await?;
        let list = List::page_locally(got.value.as_array().cloned().unwrap_or_default(), paging);
        self.out
            .list(list.cached(got.cached_at), catalog::ACHIEVEMENTS)
    }

    pub(crate) async fn workouts(&self, command: WorkoutsCommand) -> Result<(), CliError> {
        match command {
            WorkoutsCommand::List(paging) => self.workout_list(&paging).await,
            WorkoutsCommand::Get { id } => {
                let got = self.workout(&id).await?;
                self.out.item(got.value, catalog::WORKOUT, got.cached_at)
            }
            WorkoutsCommand::Graph { id, samples, every } => self.graph(&id, samples, every).await,
        }
    }

    async fn workout_page(&self, page: u32, limit: u32) -> Result<Fetched, CliError> {
        let key = format!("workouts page={page} limit={limit}");
        self.cached(Group::Account, &key, || self.client.workouts(page, limit))
            .await
    }

    async fn workout_list(&self, paging: &Paging) -> Result<(), CliError> {
        if paging.all {
            let (mut all, mut at, mut page) = (Vec::new(), None, 0);
            loop {
                let got = self.workout_page(page, 100).await?;
                let batch = items(&got.value, "workouts");
                let more = got.value["show_next"] == true && !batch.is_empty();
                at = if page == 0 {
                    got.cached_at
                } else {
                    oldest(at, got.cached_at)
                };
                all.extend(batch);
                if !more {
                    break;
                }
                page += 1;
            }
            let total = Some(all.len() as u64);
            let list = List {
                items: all,
                total,
                next: None,
                cached_at: at,
            };
            return self.out.list(list, catalog::WORKOUT_LIST);
        }
        let got = self.workout_page(paging.page, paging.limit).await?;
        let list = List {
            items: items(&got.value, "workouts"),
            total: got.value["total"].as_u64(),
            next: (got.value["show_next"] == true).then(|| paging.next_flags()),
            cached_at: got.cached_at,
        };
        self.out.list(list, catalog::WORKOUT_LIST)
    }

    /// One workout, kept until evicted once it is finished.
    async fn workout(&self, id: &WorkoutId) -> Result<Fetched, CliError> {
        self.cache
            .get(
                Group::Workouts,
                &format!("workout {id}"),
                |value| value["status"] == "COMPLETE",
                || async { json(&self.client.workout(id).await?) },
            )
            .await
    }

    async fn graph(&self, id: &WorkoutId, samples: bool, every: u32) -> Result<(), CliError> {
        // Kept until evicted only for a finished workout; the workout
        // itself comes from the cache when it can.
        let finished = self.workout(id).await?.value["status"] == "COMPLETE";
        let got = self
            .cache
            .get(
                Group::Workouts,
                &format!("graph {id} every={every}"),
                |_| finished,
                || async { json(&self.client.performance_graph(id, every).await?) },
            )
            .await?;
        let mut defaults = catalog::GRAPH.to_vec();
        if samples {
            defaults.extend_from_slice(catalog::GRAPH_SAMPLES);
        }
        self.out.item(got.value, &defaults, got.cached_at)
    }

    pub(crate) async fn classes(&self, command: ClassesCommand) -> Result<(), CliError> {
        match command {
            ClassesCommand::Search(args) => self.search(&args).await,
            ClassesCommand::Get { class } => {
                let got = self.class_details(&class).await?;
                self.out.item(got.value, catalog::CLASS, got.cached_at)
            }
            ClassesCommand::Filters { discipline } => {
                let got = self
                    .cached(Group::Library, &format!("filters {discipline}"), || {
                        self.client.class_filters(&discipline)
                    })
                    .await?;
                self.out.item(got.value, catalog::FILTERS, got.cached_at)
            }
            ClassesCommand::Categories(paging) => {
                let got = self
                    .cached(Group::Library, "categories", || {
                        self.client.browse_categories()
                    })
                    .await?;
                let list =
                    List::page_locally(got.value.as_array().cloned().unwrap_or_default(), &paging);
                self.out
                    .list(list.cached(got.cached_at), catalog::CATEGORIES)
            }
        }
    }

    async fn class_details(&self, class: &RideId) -> Result<Fetched, CliError> {
        self.cached(Group::Classes, &format!("class {class}"), || {
            self.client.class_details(class)
        })
        .await
    }

    async fn search(&self, args: &SearchArgs) -> Result<(), CliError> {
        let instructor = match &args.instructor {
            Some(wanted) => Some(self.instructor_id(wanted).await?),
            None => None,
        };
        let mut query = ClassQuery::new(&args.discipline).sort(sort(args.sort), !args.ascending);
        if let Some(minutes) = args.duration {
            query = query.duration(Duration::from_secs(minutes * 60));
        }
        if let Some(instructor) = &instructor {
            query = query.instructor(instructor);
        }
        if let Some(class_type) = &args.class_type {
            query = query.class_type(class_type);
        }
        if args.bookmarked {
            query = query.favorites_only();
        }
        // Every argument that changes the result is in the key.
        let base = format!(
            "search discipline={} duration={:?} instructor={:?} class_type={:?} bookmarked={} sort={:?} ascending={}",
            args.discipline,
            args.duration,
            instructor,
            args.class_type,
            args.bookmarked,
            args.sort,
            args.ascending,
        );

        let (mut page, limit) = if args.paging.all {
            (0, 100)
        } else {
            (args.paging.page, args.paging.limit)
        };
        let (mut all, mut at, mut first) = (Vec::new(), None, true);
        loop {
            let paged = query.clone().page(page, limit);
            let got = self
                .cache
                .get(Group::Classes, &format!("{base} page={page} limit={limit}"), always, || async {
                    let batch = self.client.classes(&paged).await?;
                    let rides = batch
                        .rides
                        .iter()
                        .map(|ride| {
                            let mut item = json(ride)?;
                            // The page carries instructors separately; each
                            // class gets its own, so `instructor.name` works
                            // like everywhere else.
                            if item.get("instructor").is_none_or(Value::is_null)
                                && let Some(instructor) = batch.instructor_of(ride)
                            {
                                item["instructor"] = json(instructor)?;
                            }
                            Ok(item)
                        })
                        .collect::<Result<Vec<_>, CliError>>()?;
                    Ok(json!({ "rides": rides, "total": batch.total, "show_next": batch.show_next }))
                })
                .await?;
            let batch = items(&got.value, "rides");
            let more = got.value["show_next"] == true && !batch.is_empty();
            at = if first {
                got.cached_at
            } else {
                oldest(at, got.cached_at)
            };
            first = false;
            all.extend(batch);
            if !args.paging.all {
                let list = List {
                    items: all,
                    total: got.value["total"].as_u64(),
                    next: more.then(|| args.paging.next_flags()),
                    cached_at: at,
                };
                return self.out.list(list, catalog::CLASS_LIST);
            }
            if !more {
                break;
            }
            page += 1;
        }
        let total = Some(all.len() as u64);
        let list = List {
            items: all,
            total,
            next: None,
            cached_at: at,
        };
        self.out.list(list, catalog::CLASS_LIST)
    }

    async fn instructor_list(&self) -> Result<Fetched, CliError> {
        self.cached(Group::Library, "instructors", || self.client.instructors())
            .await
    }

    /// An instructor id from an id, an exact name, or a unique part of one.
    async fn instructor_id(&self, wanted: &str) -> Result<String, CliError> {
        if wanted.parse::<RideId>().is_ok() {
            return Ok(wanted.to_owned());
        }
        let instructors = self.instructor_list().await?.value;
        let all = instructors.as_array().cloned().unwrap_or_default();
        let name = |i: &Value| i["name"].as_str().unwrap_or_default().to_owned();
        let id = |i: &Value| i["id"].as_str().unwrap_or_default().to_owned();
        let lower = wanted.to_lowercase();
        if let Some(exact) = all.iter().find(|i| name(i).to_lowercase() == lower) {
            return Ok(id(exact));
        }
        let partial: Vec<&Value> = all
            .iter()
            .filter(|i| name(i).to_lowercase().contains(&lower))
            .collect();
        match partial.as_slice() {
            [one] => Ok(id(one)),
            [] => Err(CliError::invalid_input(
                "--instructor",
                format!(
                    "no instructor named like `{wanted}`; see `spinstack instructors list --all`"
                ),
            )),
            many => {
                let names: Vec<String> = many.iter().map(|i| name(i)).collect();
                Err(CliError::invalid_input(
                    "--instructor",
                    format!("`{wanted}` matches several: {}", names.join(", ")),
                )
                .with("matches", names))
            }
        }
    }

    pub(crate) async fn instructors(&self, command: InstructorsCommand) -> Result<(), CliError> {
        let InstructorsCommand::List { discipline, paging } = command;
        let got = self.instructor_list().await?;
        let mut all = got.value.as_array().cloned().unwrap_or_default();
        if let Some(discipline) = discipline {
            all.retain(|i| {
                i["fitness_disciplines"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|d| d == discipline.as_str()))
            });
        }
        let list = List::page_locally(all, &paging).cached(got.cached_at);
        self.out.list(list, catalog::INSTRUCTORS)
    }

    pub(crate) async fn library(&self) -> Result<(), CliError> {
        let got = self
            .cached(Group::Library, "library", || self.client.library_metadata())
            .await?;
        self.out.item(got.value, catalog::LIBRARY, got.cached_at)
    }

    /// The Stack, always fresh; class details from the cache.
    pub(crate) async fn stack(&self, command: StackCommand) -> Result<(), CliError> {
        let StackCommand::Show { details } = command;
        let stack = self.client.stack().await?;
        let mut all = Vec::with_capacity(stack.classes.len());
        for (i, token) in stack.classes.iter().enumerate() {
            let mut item = json!({
                "position": i + 1,
                "ride_id": token.ride_id(),
                "class_token": token,
            });
            if details {
                let ride = self.class_details(token.ride_id()).await?.value["ride"].take();
                if let (Value::Object(item), Value::Object(ride)) = (&mut item, ride) {
                    for (key, value) in ride {
                        item.entry(key).or_insert(value);
                    }
                }
            }
            all.push(item);
        }
        let total = Some(all.len() as u64);
        let defaults = if details {
            catalog::STACK_DETAILS
        } else {
            catalog::STACK
        };
        self.out.list(
            List {
                items: all,
                total,
                next: None,
                cached_at: None,
            },
            defaults,
        )
    }

    /// The calendar, always fresh.
    pub(crate) async fn schedule(&self, command: ScheduleCommand) -> Result<(), CliError> {
        match command {
            ScheduleCommand::List {
                from,
                to,
                days,
                paging,
            } => {
                let from = from.unwrap_or_else(Timestamp::now);
                let to = match to {
                    Some(to) => to,
                    None => from
                        .checked_add(jiff::SignedDuration::from_hours(24 * i64::from(days)))
                        .map_err(|_| CliError::invalid_input("--days", "too far ahead"))?,
                };
                if to <= from {
                    return Err(CliError::invalid_input("--to", "must be after --from"));
                }
                let entries = self.client.schedule(from, to).await?;
                let all = entries.iter().map(entry).collect::<Result<Vec<_>, _>>()?;
                self.out
                    .list(List::page_locally(all, &paging), catalog::SCHEDULE)
            }
            ScheduleCommand::Get { id } => {
                match self
                    .client
                    .scheduled_class(&ScheduledItemId::new(id))
                    .await?
                {
                    Some(found) => self.out.item(entry(&found)?, catalog::SCHEDULE, None),
                    None => Err(spinstack::Error::NotFound.into()),
                }
            }
        }
    }
}

fn sort(sort: Sort) -> ClassSort {
    match sort {
        Sort::AirTime => ClassSort::AirTime,
        Sort::Difficulty => ClassSort::Difficulty,
        Sort::Popularity => ClassSort::Popularity,
        Sort::TopRated => ClassSort::TopRated,
        Sort::Trending => ClassSort::Trending,
    }
}

/// A calendar entry, with the class's ride id read from its token.
fn entry(class: &ScheduledClass) -> Result<Value, CliError> {
    let mut item = json(class)?;
    item["ride_id"] = json(&class.ride_id())?;
    Ok(item)
}
