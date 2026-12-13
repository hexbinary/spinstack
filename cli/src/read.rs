//! The read commands: everything that looks and changes nothing.

use std::time::Duration;

use serde_json::{Value, json};
use spinstack::classes::ClassSort;
use spinstack::ids::{RideId, WorkoutId};
use spinstack::schedule::ScheduledItemId;
use spinstack::{ClassQuery, Client, Instructor, ScheduledClass, Timestamp};

use crate::args::{
    ClassesCommand, InstructorsCommand, Paging, ScheduleCommand, SearchArgs, Sort, StackCommand,
    WorkoutsCommand,
};
use crate::catalog;
use crate::fail::CliError;
use crate::output::Output;
use crate::view::{List, json};

pub(crate) async fn me(client: &Client, out: &Output) -> Result<(), CliError> {
    out.item(json(&client.me().await?)?, catalog::ME)
}

pub(crate) async fn overview(client: &Client, out: &Output) -> Result<(), CliError> {
    out.item(json(&client.overview().await?)?, catalog::OVERVIEW)
}

pub(crate) async fn achievements(
    client: &Client,
    paging: &Paging,
    out: &Output,
) -> Result<(), CliError> {
    let items = values(&client.achievements().await?)?;
    out.list(List::page_locally(items, paging), catalog::ACHIEVEMENTS)
}

pub(crate) async fn workouts(
    client: &Client,
    command: WorkoutsCommand,
    out: &Output,
) -> Result<(), CliError> {
    match command {
        WorkoutsCommand::List(paging) => workout_list(client, &paging, out).await,
        WorkoutsCommand::Get { id } => {
            out.item(json(&client.workout(&id).await?)?, catalog::WORKOUT)
        }
        WorkoutsCommand::Graph { id, samples, every } => {
            graph(client, &id, samples, every, out).await
        }
    }
}

async fn workout_list(client: &Client, paging: &Paging, out: &Output) -> Result<(), CliError> {
    if paging.all {
        let mut items = Vec::new();
        let mut page = 0;
        loop {
            let batch = client.workouts(page, 100).await?;
            let more = batch.show_next && !batch.workouts.is_empty();
            items.extend(values(&batch.workouts)?);
            if !more {
                break;
            }
            page += 1;
        }
        let total = Some(items.len() as u64);
        return out.list(
            List {
                items,
                total,
                next: None,
            },
            catalog::WORKOUT_LIST,
        );
    }
    let batch = client.workouts(paging.page, paging.limit).await?;
    let list = List {
        items: values(&batch.workouts)?,
        total: batch.total,
        next: batch.show_next.then(|| paging.next_flags()),
    };
    out.list(list, catalog::WORKOUT_LIST)
}

async fn graph(
    client: &Client,
    id: &WorkoutId,
    samples: bool,
    every: u32,
    out: &Output,
) -> Result<(), CliError> {
    let graph = client.performance_graph(id, every).await?;
    let mut defaults = catalog::GRAPH.to_vec();
    if samples {
        defaults.extend_from_slice(catalog::GRAPH_SAMPLES);
    }
    out.item(json(&graph)?, &defaults)
}

pub(crate) async fn classes(
    client: &Client,
    command: ClassesCommand,
    out: &Output,
) -> Result<(), CliError> {
    match command {
        ClassesCommand::Search(args) => search(client, &args, out).await,
        ClassesCommand::Get { class } => {
            out.item(json(&client.class_details(&class).await?)?, catalog::CLASS)
        }
        ClassesCommand::Filters { discipline } => out.item(
            json(&client.class_filters(&discipline).await?)?,
            catalog::FILTERS,
        ),
        ClassesCommand::Categories(paging) => {
            let items = values(&client.browse_categories().await?)?;
            out.list(List::page_locally(items, &paging), catalog::CATEGORIES)
        }
    }
}

async fn search(client: &Client, args: &SearchArgs, out: &Output) -> Result<(), CliError> {
    let mut query = ClassQuery::new(&args.discipline).sort(sort(args.sort), !args.ascending);
    if let Some(minutes) = args.duration {
        query = query.duration(Duration::from_secs(minutes * 60));
    }
    if let Some(instructor) = &args.instructor {
        query = query.instructor(instructor_id(client, instructor).await?);
    }
    if let Some(class_type) = &args.class_type {
        query = query.class_type(class_type);
    }
    if args.bookmarked {
        query = query.favorites_only();
    }

    let mut items = Vec::new();
    let mut page = if args.paging.all { 0 } else { args.paging.page };
    let limit = if args.paging.all {
        100
    } else {
        args.paging.limit
    };
    loop {
        let batch = client.classes(&query.clone().page(page, limit)).await?;
        for ride in &batch.rides {
            let mut item = json(ride)?;
            // The page carries instructors separately; each class gets its
            // own, so `instructor.name` works like everywhere else.
            if item.get("instructor").is_none_or(Value::is_null)
                && let Some(instructor) = batch.instructor_of(ride)
            {
                item["instructor"] = json(instructor)?;
            }
            items.push(item);
        }
        let more = batch.show_next && !batch.rides.is_empty();
        if !args.paging.all {
            let list = List {
                items,
                total: batch.total,
                next: more.then(|| args.paging.next_flags()),
            };
            return out.list(list, catalog::CLASS_LIST);
        }
        if !more {
            break;
        }
        page += 1;
    }
    let total = Some(items.len() as u64);
    out.list(
        List {
            items,
            total,
            next: None,
        },
        catalog::CLASS_LIST,
    )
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

/// An instructor id from an id, an exact name, or a unique part of one.
async fn instructor_id(client: &Client, wanted: &str) -> Result<String, CliError> {
    if wanted.parse::<RideId>().is_ok() {
        return Ok(wanted.to_owned());
    }
    let instructors = client.instructors().await?;
    let name = |i: &Instructor| i.name.clone().unwrap_or_default();
    let lower = wanted.to_lowercase();
    if let Some(exact) = instructors.iter().find(|i| name(i).to_lowercase() == lower) {
        return Ok(exact.id.clone());
    }
    let partial: Vec<&Instructor> = instructors
        .iter()
        .filter(|i| name(i).to_lowercase().contains(&lower))
        .collect();
    match partial.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => Err(CliError::invalid_input(
            "--instructor",
            format!("no instructor named like `{wanted}`; see `spinstack instructors list --all`"),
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

pub(crate) async fn instructors(
    client: &Client,
    command: InstructorsCommand,
    out: &Output,
) -> Result<(), CliError> {
    let InstructorsCommand::List { discipline, paging } = command;
    let mut instructors = client.instructors().await?;
    if let Some(discipline) = discipline {
        instructors.retain(|i| i.fitness_disciplines.iter().any(|d| d == &discipline));
    }
    out.list(
        List::page_locally(values(&instructors)?, &paging),
        catalog::INSTRUCTORS,
    )
}

pub(crate) async fn library(client: &Client, out: &Output) -> Result<(), CliError> {
    out.item(json(&client.library_metadata().await?)?, catalog::LIBRARY)
}

pub(crate) async fn stack(
    client: &Client,
    command: StackCommand,
    out: &Output,
) -> Result<(), CliError> {
    let StackCommand::Show { details } = command;
    let stack = client.stack().await?;
    let mut items = Vec::with_capacity(stack.classes.len());
    for (i, token) in stack.classes.iter().enumerate() {
        let mut item = json!({
            "position": i + 1,
            "ride_id": token.ride_id(),
            "class_token": token,
        });
        if details {
            let ride = client.class_details(token.ride_id()).await?.ride;
            if let (Value::Object(item), Value::Object(ride)) = (&mut item, json(&ride)?) {
                for (key, value) in ride {
                    item.entry(key).or_insert(value);
                }
            }
        }
        items.push(item);
    }
    let total = Some(items.len() as u64);
    let defaults = if details {
        catalog::STACK_DETAILS
    } else {
        catalog::STACK
    };
    out.list(
        List {
            items,
            total,
            next: None,
        },
        defaults,
    )
}

pub(crate) async fn schedule(
    client: &Client,
    command: ScheduleCommand,
    out: &Output,
) -> Result<(), CliError> {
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
            let entries = client.schedule(from, to).await?;
            let items = entries.iter().map(entry).collect::<Result<Vec<_>, _>>()?;
            out.list(List::page_locally(items, &paging), catalog::SCHEDULE)
        }
        ScheduleCommand::Get { id } => {
            match client.scheduled_class(&ScheduledItemId::new(id)).await? {
                Some(found) => out.item(entry(&found)?, catalog::SCHEDULE),
                None => Err(spinstack::Error::NotFound.into()),
            }
        }
    }
}

/// A calendar entry, with the class's ride id read from its token.
fn entry(class: &ScheduledClass) -> Result<Value, CliError> {
    let mut item = json(class)?;
    item["ride_id"] = json(&class.ride_id())?;
    Ok(item)
}

fn values<T: serde::Serialize>(items: &[T]) -> Result<Vec<Value>, CliError> {
    items.iter().map(json).collect()
}
