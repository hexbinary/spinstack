//! Reads the shape of the gateway's reschedule mutation from its
//! validation errors. **Changes nothing on the account.**
//!
//! Every mutation sent here carries a made-up argument, `zzzProbe`. A
//! GraphQL server validates the whole document before executing any of it
//! (GraphQL spec, "Validation"), and an unknown argument fails validation,
//! so none of these mutations runs. The errors still name what the gateway
//! expected: argument names and types, return types, union members.
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...  SPINSTACK_USER_AGENT=...
//! export SPINSTACK_TOKEN_FILE=~/.config/spinstack/tokens.json
//! cargo run --example probe
//! ```
//!
//! Prints each probe's error messages: schema names and our own made-up
//! input, nothing from the account. A probe whose mutation came back with
//! data is flagged loudly; that should never happen.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::process::ExitCode;

use serde_json::{Value, json};
use spinstack::Client;
use spinstack::auth::AuthConfig;
use spinstack::store::FileStore;

/// (what it asks, the document). Every mutation includes `zzzProbe`.
const PROBES: &[(&str, &str)] = &[
    (
        "control: a mutation we know (addClassToSchedule) with a bad argument",
        "mutation { addClassToSchedule(zzzProbe: 1) { __typename } }",
    ),
    (
        "is introspection open? (a read-only query)",
        "query { __type(name: \"Mutation\") { fields { name args { name type { name kind ofType { name kind } } } } } }",
    ),
    (
        "which mutation fields look like reschedule? (misspelt on purpose)",
        "mutation { reschedul(zzzProbe: 1) { __typename } }",
    ),
    (
        "rescheduleClass: required arguments, return type",
        "mutation { rescheduleClass(zzzProbe: 1) { zzzField } }",
    ),
    (
        "rescheduleClass: which union members exist",
        "mutation { rescheduleClass(zzzProbe: 1) { __typename \
         ... on ScheduledClass { id } \
         ... on CannotRescheduleClassError { message } \
         ... on CannotScheduleClassError { message } \
         ... on ScheduledClassDoesNotExistError { message } } }",
    ),
    (
        "rescheduleClass(input: ...): the input's fields",
        "mutation { rescheduleClass(zzzProbe: 1, input: { zzzProbe: 1 }) { __typename } }",
    ),
    (
        "rescheduleClass(scheduledClassInput: ...): the input's fields",
        "mutation { rescheduleClass(zzzProbe: 1, scheduledClassInput: { zzzProbe: 1 }) { __typename } }",
    ),
    (
        "rescheduleClass(rescheduleClassInput: ...): the input's fields",
        "mutation { rescheduleClass(zzzProbe: 1, rescheduleClassInput: { zzzProbe: 1 }) { __typename } }",
    ),
    (
        "query for one scheduled class: which fields look like it?",
        "query { scheduledClas(zzzProbe: 1) { __typename } }",
    ),
    (
        "scheduledClass query: arguments and return type",
        "query { scheduledClass(zzzProbe: 1) { zzzField } }",
    ),
    (
        "scheduledClass query: result types",
        "query { scheduledClass(zzzProbe: 1) { __typename \
         ... on ScheduledClass { id } \
         ... on ScheduledClassDoesNotExistError { message } } }",
    ),
];

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = AuthConfig::new(env("SPINSTACK_CLIENT_ID")?, env("SPINSTACK_USER_AGENT")?);
    let client = Client::builder(config)
        .token_store(FileStore::new(env("SPINSTACK_TOKEN_FILE")?))
        .build()?;

    for (question, document) in PROBES {
        if document.trim_start().starts_with("mutation") && !document.contains("zzzProbe") {
            return Err(format!("refusing to send a mutation without zzzProbe: {question}").into());
        }
        println!("== {question}");
        let answer = match client.graphql_raw(document, json!({})).await {
            Ok(answer) => answer,
            Err(err) => {
                println!("   request failed: {err}");
                continue;
            }
        };
        let executed = answer
            .get("data")
            .and_then(Value::as_object)
            .is_some_and(|data| data.values().any(|v| !v.is_null()));
        if executed && document.trim_start().starts_with("mutation") {
            println!("   !!! A MUTATION RETURNED DATA. Stop and tell Claude. !!!");
        }
        if executed && !document.trim_start().starts_with("mutation") {
            println!("   data returned:");
            println!("{}", serde_json::to_string_pretty(&answer["data"])?);
        }
        let errors = answer.get("errors").and_then(Value::as_array);
        match errors {
            Some(errors) if !errors.is_empty() => {
                for error in errors {
                    let message = error.get("message").and_then(Value::as_str).unwrap_or("?");
                    println!("   - {message}");
                }
            }
            _ => println!("   (no errors)"),
        }
    }
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}
