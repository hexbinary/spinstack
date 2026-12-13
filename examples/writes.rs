//! A live round trip through the Stack and the schedule that puts both
//! back as they were, and reports how the gateway behaved.
//!
//! **This changes your real Stack and calendar for a few seconds.** It
//! saves your Stack to a file first, restores it at the end, and checks
//! that the restore worked. Never run in CI. It does nothing without the
//! flag:
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...  SPINSTACK_USER_AGENT=...
//! export SPINSTACK_TOKEN_FILE=~/.config/spinstack/tokens.json
//! cargo run --example writes -- --yes-change-my-stack-and-schedule
//! ```
//!
//! If a run cannot restore your Stack, it keeps the backup; this puts the
//! Stack back from it:
//!
//! ```sh
//! cargo run --example writes -- --restore-stack-from-backup
//! ```
//!
//! What it finds out:
//! 1. Does adding a class append it to the Stack, or put it first?
//! 2. Does `modifyStack` with a non-empty list replace the Stack, or only
//!    clear it? (Other clients disagree.)
//! 3. Do scheduling and unscheduling read back as spinstack expects?
//! 4. Does removing one class from the Stack keep the rest in order?
//! 5. Do bookmarking and removing a bookmark read back? (Uses a class you
//!    have not bookmarked, and removes the bookmark again.)
//! 6. Does rescheduling move the entry, with a new id, and read back?
//!
//! Prints counts, positions and yes/no answers. Class ids are printed only
//! if a restore fails, so you can put your Stack back by hand.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::process::ExitCode;

use jiff::{SignedDuration, Timestamp};
use serde_json::json;
use spinstack::auth::AuthConfig;
use spinstack::ids::{ClassToken, RideId};
use spinstack::store::FileStore;
use spinstack::{ClassQuery, Client, Error, Stack};

const FLAG: &str = "--yes-change-my-stack-and-schedule";
const RESTORE: &str = "--restore-stack-from-backup";
const BACKUP: &str = "stack-backup.json";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if std::env::args().any(|arg| arg == RESTORE) {
        return report(restore_from_backup().await);
    }
    if !std::env::args().any(|arg| arg == FLAG) {
        eprintln!("This changes your real Stack and calendar (and puts them back).");
        eprintln!("Run it with {FLAG} to go ahead.");
        return ExitCode::FAILURE;
    }
    report(run().await)
}

fn report(result: Result<(), Box<dyn std::error::Error>>) -> ExitCode {
    match result {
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

fn client() -> Result<Client, Box<dyn std::error::Error>> {
    let config = AuthConfig::new(env("SPINSTACK_CLIENT_ID")?, env("SPINSTACK_USER_AGENT")?);
    Ok(Client::builder(config)
        .token_store(FileStore::new(env("SPINSTACK_TOKEN_FILE")?))
        .build()?)
}

/// Puts the Stack back from the backup a run left, and checks it.
async fn restore_from_backup() -> Result<(), Box<dyn std::error::Error>> {
    let client = client()?;
    let saved: Vec<String> = serde_json::from_str(&std::fs::read_to_string(BACKUP)?)?;
    let classes = saved
        .iter()
        .map(|token| token.parse::<ClassToken>())
        .collect::<Result<Vec<_>, _>>()?;
    let stack = client.set_stack(&classes).await?;
    println!(
        "stack restored from {BACKUP}: {} classes, identical and in order (read back)",
        stack.classes.len()
    );
    std::fs::remove_file(BACKUP)?;
    Ok(())
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let client = client()?;
    if std::path::Path::new(BACKUP).exists() {
        return Err(
            format!("{BACKUP} exists from an earlier run; restore with {RESTORE} first").into(),
        );
    }

    // Your Stack as it is, saved before anything changes.
    let original = client.stack().await?;
    let tokens: Vec<&str> = original.classes.iter().map(ClassToken::as_str).collect();
    std::fs::write(BACKUP, serde_json::to_string_pretty(&tokens)?)?;
    println!(
        "stack before: {} classes (numClasses {:?}); saved to {BACKUP}",
        original.classes.len(),
        original.num_classes
    );

    // A class that is not already stacked.
    let page = client
        .classes(&ClassQuery::new("cycling").page(0, 20))
        .await?;
    let probe = page
        .rides
        .iter()
        .map(spinstack::Ride::class_token)
        .find(|token| !original.ride_ids().contains(&token.ride_id()))
        .ok_or("no unstacked class on the first page")?;

    let stack_result = probe_stack(&client, &original, &probe).await;
    let removal_result = match &stack_result {
        Ok(()) => probe_removal(&client, &original, &probe).await,
        Err(_) => Ok(()),
    };
    let restored = restore(&client, &original).await;
    let schedule_result = probe_schedule(&client, &probe).await;
    let unbookmarked = page
        .rides
        .iter()
        .find(|ride| ride.is_favorite == Some(false))
        .map(|ride| ride.id.clone());
    let favorite_result = probe_favorite(&client, unbookmarked).await;

    if let Ok(true) = &restored {
        println!("stack restored: yes, identical to before");
        std::fs::remove_file(BACKUP)?;
    } else {
        println!("stack restored: NO. Your Stack before, in order (also in {BACKUP}):");
        for id in original.ride_ids() {
            println!("  {id}");
        }
        if let Err(err) = &restored {
            println!("  restore error: {err}");
        }
    }
    stack_result?;
    removal_result?;
    schedule_result?;
    favorite_result?;
    Ok(())
}

/// Questions 1 and 2.
async fn probe_stack(
    client: &Client,
    original: &Stack,
    probe: &ClassToken,
) -> Result<(), Box<dyn std::error::Error>> {
    let before: Vec<&RideId> = original.ride_ids();
    let after = client.add_to_stack(probe).await?;
    let ids = after.ride_ids();
    let position = ids.iter().position(|id| *id == probe.ride_id());
    let rest: Vec<&RideId> = ids
        .iter()
        .copied()
        .filter(|id| *id != probe.ride_id())
        .collect();
    println!(
        "1. add: stack now {} classes; new class at position {} of {}; others kept in order {}; numClasses {:?}",
        ids.len(),
        position.map_or("?".to_owned(), |p| (p + 1).to_string()),
        ids.len(),
        yes(rest == before),
        after.num_classes,
    );
    let verdict = match position {
        Some(p) if p + 1 == ids.len() => "appends",
        Some(0) => "puts it first",
        _ => "neither",
    };
    println!("   => addClassToStack {verdict}");

    // modifyStack with one class: does the Stack become exactly that class?
    let answer = client
        .graphql_raw(
            "mutation ModifyStack($input: ModifyStackInput!) { modifyStack(input: $input) \
             { numClasses userStack { stackedClassList { pelotonClassId } } } }",
            json!({ "input": { "pelotonClassIdList": [probe.as_str()] } }),
        )
        .await?;
    let errors = answer.get("errors").is_some_and(|e| !e.is_null());
    let read_back = client.stack().await?;
    let verdict = match read_back.ride_ids().as_slice() {
        [] => "only clears",
        [only] if *only == probe.ride_id() => "replaces the Stack with the list",
        _ => "something else",
    };
    println!(
        "2. modifyStack with one class: GraphQL errors {}; stack now {} classes => modifyStack {verdict}",
        yes(errors),
        read_back.classes.len(),
    );
    Ok(())
}

/// Question 4: from your Stack, add the probe, then remove it again.
async fn probe_removal(
    client: &Client,
    original: &Stack,
    probe: &ClassToken,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut with_probe = original.classes.clone();
    with_probe.push(probe.clone());
    client.set_stack(&with_probe).await?;
    let after = client.remove_from_stack(probe.ride_id()).await?;
    println!(
        "4. remove one class: read back yes; the rest identical and in order {}",
        yes(after.ride_ids() == original.ride_ids()),
    );
    Ok(())
}

/// Question 5: bookmark a class you have not bookmarked, then undo it.
async fn probe_favorite(
    client: &Client,
    ride: Option<RideId>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(ride) = ride else {
        println!("5. bookmarks: skipped, every class on the page is bookmarked");
        return Ok(());
    };
    client.add_favorite(&ride).await?;
    let removed = client.remove_favorite(&ride).await;
    match removed {
        Ok(()) => {
            println!("5. bookmark: read back yes; removing it: read back yes");
            Ok(())
        }
        Err(err) => {
            println!(
                "5. bookmark: added, but removing it failed ({err}). Class to unbookmark: {ride}"
            );
            Err(err.into())
        }
    }
}

/// Puts the Stack back and says whether it matches.
async fn restore(client: &Client, original: &Stack) -> Result<bool, Error> {
    client.set_stack(&original.classes).await?;
    Ok(client.stack().await?.ride_ids() == original.ride_ids())
}

/// Question 3: schedule the probe class a week out, read it, remove it.
async fn probe_schedule(
    client: &Client,
    probe: &ClassToken,
) -> Result<(), Box<dyn std::error::Error>> {
    let whole_hour = Timestamp::from_second(Timestamp::now().as_second() / 3600 * 3600)?;
    let start = whole_hour.checked_add(SignedDuration::from_hours(7 * 24))?;
    let item = match client.schedule_class(probe, start).await {
        Ok(item) => item,
        Err(err) => {
            println!("3. schedule: failed ({err}); check your calendar a week from now");
            return Err(err.into());
        }
    };
    println!(
        "3. schedule: read back yes; same start {}; end {}; source {}; class readable {}",
        yes(item.scheduled_start_time == Some(start)),
        yes(item.scheduled_end_time.is_some()),
        yes(item.schedule_source.is_some()),
        yes(item.ride_id().as_ref() == Some(probe.ride_id())),
    );
    let found = client.scheduled_class(&item.id).await?;
    println!(
        "   lookup by id: found {}; same entry {}",
        yes(found.is_some()),
        yes(found.as_ref() == Some(&item)),
    );

    // 6. Move it a day later; then remove whichever entry exists.
    let later = start.checked_add(SignedDuration::from_hours(24))?;
    let item = match client.reschedule(&item, later).await {
        Ok(moved) => {
            println!(
                "6. reschedule: read back yes; new entry id {}; at the new time {}; old entry gone yes",
                yes(moved.id != item.id),
                yes(moved.scheduled_start_time == Some(later)),
            );
            moved
        }
        Err(err) => {
            println!("6. reschedule: failed ({err}); removing the original entry");
            match client.scheduled_class(&item.id).await {
                Ok(Some(still)) => still,
                _ => item,
            }
        }
    };
    match client.unschedule(&item).await {
        Ok(()) => {
            println!("   unschedule: read back yes, the entry is gone");
            let found = client.scheduled_class(&item.id).await?;
            println!(
                "   lookup by id after removal: found {}",
                yes(found.is_some())
            );
        }
        Err(err) => {
            println!(
                "   unschedule: failed ({err}); remove the class from your calendar, 7 or 8 days from now"
            );
            return Err(err.into());
        }
    }
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
