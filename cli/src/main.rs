//! `spinstack`: an agent-friendly command line for the Peloton API, built on
//! the spinstack library (ADR-0003).
//!
//! Data goes to stdout (JSON when piped), every failure to stderr as one
//! JSON object with a fixed exit code, and nothing ever prompts except
//! `auth login` at a terminal.

mod args;
mod auth;
mod cache;
mod catalog;
mod config;
mod fail;
mod output;
mod paths;
mod read;
mod schema;
mod session;
mod view;
mod write;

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
    match runtime.block_on(run(cli.command, &cli.global, &out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => err.report(),
    }
}

async fn run(
    command: args::Command,
    global: &args::Global,
    out: &output::Output,
) -> Result<(), CliError> {
    use args::Command;
    if let Command::Schema = command {
        out.object(&schema::document());
        return Ok(());
    }
    let paths = paths::Paths::resolve()?;
    match command {
        Command::Auth { command } => return auth::run(command, &paths, out).await,
        Command::Cache { command } => {
            match command {
                args::CacheCommand::Status => out.object(&cache::status(&paths)),
                args::CacheCommand::Clear => {
                    let removed = cache::clear(&paths)
                        .map_err(|err| CliError::local("emptying the cache", &err))?;
                    out.object(&serde_json::json!({ "cleared": removed }));
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let config = config::Config::load(&paths)?
        .ok_or_else(|| CliError::login_required("not logged in on this machine"))?;
    let client = session::client(&config, &paths)?;
    let cache = cache::Cache::new(&paths, &config.username, global.fresh);
    let ctx = read::Ctx {
        client: &client,
        cache: &cache,
        out,
    };
    let writer = write::Writer {
        ctx: &ctx,
        paths: &paths,
        read_only: global.read_only || config.read_only,
    };
    match command {
        Command::Bookmarks { command } => writer.bookmarks(command).await,
        Command::Stack {
            command: args::StackCommand::Show { details },
        } => ctx.stack(details).await,
        Command::Stack { command } => writer.stack(command).await,
        Command::Schedule {
            command:
                command @ (args::ScheduleCommand::List { .. } | args::ScheduleCommand::Get { .. }),
        } => ctx.schedule(command).await,
        Command::Schedule { command } => writer.schedule(command).await,
        Command::Me => ctx.me().await,
        Command::Overview => ctx.overview().await,
        Command::Achievements(paging) => ctx.achievements(&paging).await,
        Command::Workouts { command } => ctx.workouts(command).await,
        Command::Classes { command } => ctx.classes(command).await,
        Command::Instructors { command } => ctx.instructors(command).await,
        Command::Library => ctx.library().await,
        Command::Auth { .. } | Command::Cache { .. } | Command::Schema => Ok(()),
    }
}
