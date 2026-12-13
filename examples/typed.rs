//! Runs every typed read on the latest workout and prints what decoded:
//! counts, slugs and units, never personal values or ids. A live check that
//! spinstack's types fit real responses.
//!
//! **This talks to Peloton with your account.** It is never run in CI.
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...  SPINSTACK_USER_AGENT=...
//! export SPINSTACK_TOKEN_FILE=~/.config/spinstack/tokens.json
//! cargo run --example typed
//! ```
//!
//! The names of fields spinstack does not model are logged through
//! `tracing`; this example installs no subscriber, so they are not shown.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::process::ExitCode;

use spinstack::Client;
use spinstack::auth::AuthConfig;
use spinstack::store::FileStore;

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
    let slugs = |list: &[spinstack::performance::Summary]| {
        list.iter()
            .map(|s| s.slug.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("  summaries: {}", slugs(&graph.summaries));
    println!("  averages:  {}", slugs(&graph.average_summaries));
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
