//! `spinstack schema`: every command, argument, flag, default field and
//! exit code as one JSON document (ADR-0003 §5). Generated from the
//! parser's own definition, so it cannot disagree with `--help`.

use clap::CommandFactory as _;
use serde_json::{Map, Value, json};

use crate::args::Cli;
use crate::catalog;

/// Bumped when a command's output changes incompatibly.
pub(crate) const OUTPUT_VERSION: u32 = 1;

pub(crate) fn document() -> Value {
    // Built, so each argument's arity and defaults are filled in.
    let mut cli = Cli::command();
    cli.build();
    let mut commands = Vec::new();
    for sub in cli.get_subcommands() {
        walk(sub, "", &mut commands);
    }
    json!({
        "name": "spinstack",
        "version": env!("CARGO_PKG_VERSION"),
        "output_version": OUTPUT_VERSION,
        "output": {
            "format": "compact JSON when stdout is not a terminal; --format json|ndjson|table",
            "lists": "{\"count\", \"total\", \"next\", \"items\": [...]}; `next` holds the flags for the next page and is absent on the last",
            "fields": "--fields a,b.c picks fields (dotted paths reach inside objects and apply to each element of a list); --fields all prints every field; an unknown name is an invalid_input error listing the valid ones",
            "times": "ISO 8601, UTC",
        },
        "global_flags": global_flags(&cli),
        "exit_codes": [
            { "code": 0, "error": null, "meaning": "ok" },
            { "code": 1, "error": "internal", "action": "report it" },
            { "code": 2, "error": "invalid_input", "action": "fix the command; `flag` names the culprit" },
            { "code": 3, "error": "login_required | login_rejected | password_unavailable | keychain | store_unreadable", "action": "stop and ask the user; `hint` says what to run" },
            { "code": 4, "error": "login_cooling_down", "action": "do not retry before `until`" },
            { "code": 5, "error": "rate_limited", "action": "wait `retry_after_s` if given, then retry once" },
            { "code": 6, "error": "not_found", "action": "check the id" },
            { "code": 7, "error": "write_not_allowed", "action": "stop and ask the user" },
            { "code": 8, "error": "not_reflected | refused | graphql", "action": "read the state again; do not blindly retry" },
            { "code": 9, "error": "upstream | network", "action": "retry later" },
            { "code": 10, "error": "decode | login_flow_changed", "action": "report it: Peloton changed something" },
        ],
        "errors": "one JSON object on stderr: {\"error\", \"message\", ...details}",
        "writes": "commands with \"writes\": true change your Peloton account. Their output is {\"write\": {\"performed\", \"action\", \"changed\", \"before\", \"after\", \"verified\", \"undo\"}}; no read prints a \"write\" key. --dry-run shows the change without making it (performed: false). --read-only refuses every write (exit 7). Every write is recorded in a local audit log.",
        "commands": commands,
    })
}

fn walk(command: &clap::Command, parent: &str, out: &mut Vec<Value>) {
    let path = if parent.is_empty() {
        command.get_name().to_owned()
    } else {
        format!("{parent} {}", command.get_name())
    };
    if command.has_subcommands() {
        for sub in command.get_subcommands() {
            walk(sub, &path, out);
        }
        return;
    }
    let mut entry = Map::new();
    entry.insert("command".to_owned(), json!(format!("spinstack {path}")));
    entry.insert("about".to_owned(), json!(text(command.get_about())));
    match catalog::WRITES.iter().find(|(name, _, _)| *name == path) {
        Some((_, changes, undo)) => {
            entry.insert("writes".to_owned(), json!(true));
            entry.insert("changes".to_owned(), json!(changes));
            entry.insert("undo".to_owned(), json!(undo));
        }
        None => {
            entry.insert("writes".to_owned(), json!(false));
        }
    }
    let (positionals, flags): (Vec<_>, Vec<_>) = command
        .get_arguments()
        .filter(|a| !a.is_global_set() && !matches!(a.get_id().as_str(), "help" | "version"))
        .partition(|a| a.is_positional());
    entry.insert(
        "arguments".to_owned(),
        Value::Array(positionals.into_iter().map(argument).collect()),
    );
    entry.insert(
        "flags".to_owned(),
        Value::Array(flags.into_iter().map(argument).collect()),
    );
    if let Some((_, defaults)) = catalog::BY_COMMAND.iter().find(|(name, _)| *name == path) {
        entry.insert("default_fields".to_owned(), json!(defaults));
    }
    if let Some(examples) = command.get_after_help() {
        let lines: Vec<String> = examples
            .to_string()
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("spinstack "))
            .map(str::to_owned)
            .collect();
        entry.insert("examples".to_owned(), json!(lines));
    }
    out.push(Value::Object(entry));
}

fn global_flags(cli: &clap::Command) -> Value {
    Value::Array(
        cli.get_arguments()
            .filter(|a| a.is_global_set())
            .map(argument)
            .collect(),
    )
}

fn argument(arg: &clap::Arg) -> Value {
    let mut entry = Map::new();
    match arg.get_long() {
        Some(long) => entry.insert("flag".to_owned(), json!(format!("--{long}"))),
        None => entry.insert("name".to_owned(), json!(arg.get_id().as_str())),
    };
    entry.insert("help".to_owned(), json!(text(arg.get_help())));
    let takes_value = arg.get_num_args().is_some_and(|n| n.takes_values());
    entry.insert("takes_value".to_owned(), json!(takes_value));
    if arg.is_required_set() {
        entry.insert("required".to_owned(), json!(true));
    }
    let defaults: Vec<String> = arg
        .get_default_values()
        .iter()
        .map(|v| v.to_string_lossy().into_owned())
        .collect();
    if let [default] = defaults.as_slice() {
        entry.insert("default".to_owned(), json!(default));
    }
    let values: Vec<String> = arg
        .get_possible_values()
        .iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| v.get_name().to_owned())
        .collect();
    if takes_value && !values.is_empty() {
        entry.insert("values".to_owned(), json!(values));
    }
    Value::Object(entry)
}

fn text(styled: Option<&clap::builder::StyledStr>) -> String {
    styled.map(ToString::to_string).unwrap_or_default()
}
