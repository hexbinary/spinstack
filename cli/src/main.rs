//! `spinstack`: an agent-friendly command line for the Peloton API, built on
//! the spinstack library (ADR-0003).
//!
//! Data goes to stdout (JSON when piped), every failure to stderr as one
//! JSON object with a fixed exit code, and nothing ever prompts except
//! `auth login` at a terminal.

mod args;
mod auth;
mod config;
mod fail;
mod output;
mod paths;
mod session;

use std::process::ExitCode;

use clap::Parser as _;

use crate::fail::CliError;

fn main() -> ExitCode {
    let cli = match args::Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => return fail::from_clap(&err),
    };
    let out = output::Output::new(cli.global.format);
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
    let paths = paths::Paths::resolve()?;
    match command {
        args::Command::Auth { command } => auth::run(command, &paths, out).await,
    }
}
