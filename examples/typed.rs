//! Runs every typed read (the latest workout, the class library) and prints
//! what decoded:
//! counts, slugs and units, never personal values or ids. A live check that
//! spinstack's types fit real responses.
//!
//! **This talks to Peloton with your account.** It is never run in CI.
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...  SPINSTACK_USER_AGENT=...
//! export SPINSTACK_TOKEN_FILE=~/.config/spinstack/tokens.json
//! cargo run --example typed
//! # Every workout on the account, and a performance graph per discipline:
//! cargo run --example typed -- --all
//! ```
//!
//! The names of fields spinstack does not model are logged through
//! `tracing`; this example installs no subscriber, so they are not shown.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::collections::BTreeMap;
use std::process::ExitCode;

use spinstack::auth::AuthConfig;
use spinstack::ids::ClassToken;
use spinstack::store::FileStore;
use spinstack::{ClassQuery, Client};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            let mut source = err.source();
            while let Some(cause) = source {
                eprintln!("  caused by: {cause}");
                source = cause.source();
            }
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = AuthConfig::new(env("SPINSTACK_CLIENT_ID")?, env("SPINSTACK_USER_AGENT")?);
    let client = Client::builder(config)
        .token_store(FileStore::new(env("SPINSTACK_TOKEN_FILE")?))
        .build()?;

    let me = client.me().await?;
    println!(
        "me: ok; username {}; {} unmodelled fields",
        if me.username.is_some() {
            "present"
        } else {
            "absent"
        },
        me.extra.len()
    );

    let page = client.workouts(0, 10).await?;
    println!(
        "workouts: {} on page 0 of {:?} ({:?} in all); show_next {}",
        page.workouts.len(),
        page.page_count,
        page.total,
        page.show_next
    );
    for workout in &page.workouts {
        let ride = workout.ride.as_ref();
        println!(
            "  {:<10} {:<12} start {} end {} class {}s instructor {}",
            workout.fitness_discipline.as_deref().unwrap_or("?"),
            workout.status.as_deref().unwrap_or("?"),
            yes(workout.start_time.is_some()),
            yes(workout.end_time.is_some()),
            ride.and_then(|r| r.duration)
                .map_or("?".to_owned(), |d| d.to_string()),
            yes(ride.and_then(|r| r.instructor.as_ref()).is_some()),
        );
    }

    let latest = page.workouts.first().ok_or("no workouts on this account")?;
    let workout = client.workout(&latest.id).await?;
    println!("workout: ok; same id {}", yes(workout.id == latest.id));

    let graph = client.performance_graph(&latest.id, 5).await?;
    println!(
        "performance graph: {} samples; {} segments; targets {}",
        graph.seconds_since_pedaling_start.len(),
        graph.segments.len(),
        yes(graph.target_metrics_performance_data.is_some()),
    );
    for metric in &graph.metrics {
        let gaps = metric.values.iter().filter(|v| v.is_none()).count();
        println!(
            "  metric {:<12} {:<6} {} values, {gaps} gaps",
            metric.slug,
            metric.display_unit.as_deref().unwrap_or("?"),
            metric.values.len(),
        );
    }
    print_graph_slugs(&graph);

    check_classes(&client, latest).await?;

    if std::env::args().any(|arg| arg == "--all") {
        decode_everything(&client).await?;
    }
    Ok(())
}

/// The class library, and whether spinstack's class tokens match Peloton's.
async fn check_classes(
    client: &Client,
    latest: &spinstack::Workout,
) -> Result<(), Box<dyn std::error::Error>> {
    let page = client
        .classes(&ClassQuery::new("cycling").page(0, 20))
        .await?;
    let resolved = page
        .rides
        .iter()
        .filter(|ride| page.instructor_of(ride).is_some())
        .count();
    println!(
        "classes: {} on page 0 of {:?} ({:?} in all); {resolved} instructors resolved",
        page.rides.len(),
        page.page_count,
        page.total,
    );

    let (mut with_token, mut exact, mut parses, mut same_class) = (0, 0, 0, 0);
    for ride in &page.rides {
        let Some(theirs) = ride
            .join_tokens
            .as_ref()
            .and_then(|t| t.on_demand.as_deref())
        else {
            continue;
        };
        with_token += 1;
        if ClassToken::from_ride(&ride.id).as_str() == theirs {
            exact += 1;
        }
        if let Ok(parsed) = theirs.parse::<ClassToken>() {
            parses += 1;
            if parsed.ride_id() == &ride.id {
                same_class += 1;
            }
        }
    }
    println!(
        "class tokens: {with_token} classes carry one; built token identical {exact}; theirs parses {parses}; names the same class {same_class}"
    );

    if let Some(ride) = &latest.ride {
        let details = client.class_details(&ride.id).await?;
        println!(
            "class details: ok; {} class types; {} instructor cues; targets {}; power zone {:?}",
            details.class_types.len(),
            details.instructor_cues.len(),
            yes(details.target_metrics_data.is_some()),
            details.is_power_zone_class,
        );
    }

    let instructors = client.instructors().await?;
    println!("instructors: {}", instructors.len());
    let filters = client.class_filters("cycling").await?;
    let names: Vec<&str> = filters.filters.iter().map(|f| f.name.as_str()).collect();
    println!(
        "filters: {} ({}); {} sorts",
        names.len(),
        names.join(", "),
        filters.sorts.len()
    );
    Ok(())
}

/// Decodes every page of workouts, then the newest workout's performance
/// graph in each discipline.
async fn decode_everything(client: &Client) -> Result<(), Box<dyn std::error::Error>> {
    let mut newest: BTreeMap<String, (usize, spinstack::ids::WorkoutId)> = BTreeMap::new();
    let mut page_number = 0;
    loop {
        let page = client.workouts(page_number, 50).await?;
        for workout in &page.workouts {
            let discipline = workout
                .fitness_discipline
                .clone()
                .unwrap_or_else(|| "?".to_owned());
            newest
                .entry(discipline)
                .and_modify(|(count, _)| *count += 1)
                .or_insert((1, workout.id.clone()));
        }
        if !page.show_next || page.workouts.is_empty() {
            break;
        }
        page_number += 1;
    }
    println!("all workouts: {} pages of 50 decoded", page_number + 1);
    for (discipline, (count, id)) in &newest {
        let graph = client.performance_graph(id, 5).await?;
        let metrics: Vec<String> = graph
            .metrics
            .iter()
            .map(|m| {
                let gaps = m.values.iter().filter(|v| v.is_none()).count();
                format!("{}({gaps} gaps)", m.slug)
            })
            .collect();
        println!(
            "  {discipline:<12} {count:>3} workouts; newest graph: {} samples, {} segments, targets {}, metrics [{}]",
            graph.seconds_since_pedaling_start.len(),
            graph.segments.len(),
            yes(graph.target_metrics_performance_data.is_some()),
            metrics.join(", "),
        );
    }
    Ok(())
}

fn print_graph_slugs(graph: &spinstack::PerformanceGraph) {
    let slugs = |list: &[spinstack::performance::Summary]| {
        list.iter()
            .map(|s| s.slug.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("  summaries: {}", slugs(&graph.summaries));
    println!("  averages:  {}", slugs(&graph.average_summaries));
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
