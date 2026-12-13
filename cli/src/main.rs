//! `spinstack`: an agent-friendly command line for the Peloton API, built on
//! the spinstack library (ADR-0003).
//!
//! Data goes to stdout (JSON when piped), every failure to stderr as one
//! JSON object with a fixed exit code, and nothing ever prompts except
//! `auth login` at a terminal.

mod args;
mod auth;
mod catalog;
mod config;
mod fail;
mod output;
mod paths;
mod read;
mod schema;
mod session;
mod view;

use std::process::ExitCode;

use clap::Parser as _;

use crate::fail::CliError;

fn main() -> ExitCode {
    let cli = match args::Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => return fail::from_clap(&err),
    };
    let fields = match view::Fields::parse(cli.global.fields.as_deref()) {
        Ok(fields) => fields,
        Err(err) => return err.report(),
    };
    let out = output::Output::new(cli.global.format, fields);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => return CliError::internal(format!("starting the runtime: {err}")).report(),
    };
    match runtime.block_on(run(cli.command, &out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => err.report(),
    }
}

async fn run(command: args::Command, out: &output::Output) -> Result<(), CliError> {
    use args::Command;
    if let Command::Schema = command {
        out.object(&schema::document());
        return Ok(());
    }
    let paths = paths::Paths::resolve()?;
    if let Command::Auth { command } = command {
        return auth::run(command, &paths, out).await;
    }
    let config = config::Config::load(&paths)?
        .ok_or_else(|| CliError::login_required("not logged in on this machine"))?;
    let client = session::client(&config, &paths)?;
    match command {
        Command::Me => read::me(&client, out).await,
        Command::Overview => read::overview(&client, out).await,
        Command::Achievements(paging) => read::achievements(&client, &paging, out).await,
        Command::Workouts { command } => read::workouts(&client, command, out).await,
        Command::Classes { command } => read::classes(&client, command, out).await,
        Command::Instructors { command } => read::instructors(&client, command, out).await,
        Command::Library => read::library(&client, out).await,
        Command::Stack { command } => read::stack(&client, command, out).await,
        Command::Schedule { command } => read::schedule(&client, command, out).await,
        Command::Auth { .. } | Command::Schema => Ok(()),
    }
}
