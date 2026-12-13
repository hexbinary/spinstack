//! The write commands (ADR-0003 §7): allowed by default, unmistakable in
//! help and output, rehearsable with `--dry-run`, recorded in an audit
//! log, and each with the command that undoes it.

use std::cell::Cell;
use std::io::Write as _;

use serde_json::{Value, json};
use spinstack::ids::{ClassToken, RideId};
use spinstack::schedule::ScheduledItemId;
use spinstack::{ScheduledClass, Timestamp};

use crate::args::{BookmarksCommand, ScheduleCommand, StackCommand, When, WriteFlags};
use crate::cache::Group;
use crate::catalog;
use crate::fail::{CliError, exit};
use crate::paths::{self, Paths};
use crate::read::Ctx;
use crate::view::Fields;

/// What a write reports: always under a top-level `"write"` key, which no
/// read ever prints, so its presence alone says the account changed (or,
/// with `performed: false`, would have).
struct Report {
    action: &'static str,
    changed: &'static str,
    before: Value,
    after: Value,
    undo: Option<String>,
}

pub(crate) struct Writer<'a> {
    ctx: &'a Ctx<'a>,
    paths: &'a Paths,
    read_only: bool,
    /// Set just before the request that changes the account. An error
    /// after it leaves the account's state unknown: the change may have
    /// been made even though its read-back failed.
    sent: Cell<bool>,
}

/// Error kinds that, once the write request is sent, do not say whether
/// it took effect. `not_reflected`, `refused` and `graphql` do say.
const UNCERTAIN_AFTER_SEND: [&str; 4] = ["upstream", "network", "rate_limited", "decode"];

impl<'a> Writer<'a> {
    pub(crate) fn new(ctx: &'a Ctx<'a>, paths: &'a Paths, read_only: bool) -> Self {
        Self {
            ctx,
            paths,
            read_only,
            sent: Cell::new(false),
        }
    }

    /// Call right before the request that changes the account.
    fn sending(&self) {
        self.sent.set(true);
    }

    pub(crate) async fn bookmarks(&self, command: BookmarksCommand) -> Result<(), CliError> {
        let (class, flags, bookmark) = match command {
            BookmarksCommand::Add { class, flags } => (class, flags, true),
            BookmarksCommand::Remove { class, flags } => (class, flags, false),
        };
        let action = if bookmark {
            "bookmarks.add"
        } else {
            "bookmarks.remove"
        };
        let args = json!({ "class": class });
        self.perform(action, args, &flags, async {
            let client = self.ctx.client;
            let before = client.class_details(&class).await?.ride.is_favorite;
            if !flags.dry_run {
                self.sending();
                if bookmark {
                    client.add_favorite(&class).await?;
                } else {
                    client.remove_favorite(&class).await?;
                }
                // Class results carry bookmark state.
                self.ctx.cache.drop_group(Group::Classes);
            }
            let undo = (before != Some(bookmark)).then(|| {
                let verb = if bookmark { "remove" } else { "add" };
                format!("spinstack bookmarks {verb} {class}")
            });
            Ok(Report {
                action,
                changed: "the class's bookmark",
                before: json!({ "class": class, "bookmarked": before }),
                after: json!({ "class": class, "bookmarked": bookmark }),
                undo,
            })
        })
        .await
    }

    pub(crate) async fn stack(&self, command: StackCommand) -> Result<(), CliError> {
        match command {
            StackCommand::Show { .. } => unreachable_read(),
            StackCommand::Add { class, flags } => {
                let args = json!({ "class": class });
                self.perform("stack.add", args, &flags, async {
                    let before = self.stack_ids().await?;
                    let after = if flags.dry_run {
                        let mut after = before.clone();
                        after.push(class.clone());
                        after
                    } else {
                        self.sending();
                        ids(&self
                            .ctx
                            .client
                            .add_to_stack(&ClassToken::from_ride(&class))
                            .await?)
                    };
                    Ok(stack_report("stack.add", &before, &after))
                })
                .await
            }
            StackCommand::Remove { class, flags } => {
                let args = json!({ "class": class });
                self.perform("stack.remove", args, &flags, async {
                    let before = self.stack_ids().await?;
                    let after = if flags.dry_run {
                        let at = before
                            .iter()
                            .position(|r| r == &class)
                            .ok_or(spinstack::Error::NotFound)?;
                        let mut after = before.clone();
                        after.remove(at);
                        after
                    } else {
                        self.sending();
                        ids(&self.ctx.client.remove_from_stack(&class).await?)
                    };
                    Ok(stack_report("stack.remove", &before, &after))
                })
                .await
            }
            StackCommand::Set {
                classes,
                from,
                yes,
                flags,
            } => {
                // Logged as given; checked inside `perform`, so a refusal
                // is logged too and read-only mode answers first.
                let args = json!({ "classes": classes, "from": from });
                self.perform("stack.set", args, &flags, async {
                    let classes = match &from {
                        Some(file) => classes_from(file)?,
                        None => classes,
                    };
                    confirm(yes, &flags, "replaces your whole Stack")?;
                    let before = self.stack_ids().await?;
                    let after = if flags.dry_run {
                        classes
                    } else {
                        self.sending();
                        let tokens: Vec<ClassToken> =
                            classes.iter().map(ClassToken::from_ride).collect();
                        ids(&self.ctx.client.set_stack(&tokens).await?)
                    };
                    Ok(stack_report("stack.set", &before, &after))
                })
                .await
            }
            StackCommand::Clear { yes, flags } => {
                self.perform("stack.clear", json!({}), &flags, async {
                    confirm(yes, &flags, "empties your Stack")?;
                    let before = self.stack_ids().await?;
                    if !flags.dry_run {
                        self.sending();
                        self.ctx.client.clear_stack().await?;
                    }
                    Ok(stack_report("stack.clear", &before, &[]))
                })
                .await
            }
        }
    }

    async fn stack_ids(&self) -> Result<Vec<RideId>, CliError> {
        Ok(ids(&self.ctx.client.stack().await?))
    }

    pub(crate) async fn schedule(&self, command: ScheduleCommand) -> Result<(), CliError> {
        match command {
            ScheduleCommand::List { .. } | ScheduleCommand::Get { .. } => unreachable_read(),
            ScheduleCommand::Add { class, when, flags } => {
                let args = json!({ "class": class, "at": when.at, "tz": when.tz });
                self.perform("schedule.add", args, &flags, async {
                    let start = start_time(&when)?;
                    let after = if flags.dry_run {
                        json!({ "ride_id": class, "scheduled_start_time": start.to_string() })
                    } else {
                        self.sending();
                        let added = self
                            .ctx
                            .client
                            .schedule_class(&ClassToken::from_ride(&class), start)
                            .await?;
                        entry(&added)?
                    };
                    let undo = after["id"]
                        .as_str()
                        .map(|id| format!("spinstack schedule remove {id}"));
                    Ok(Report {
                        action: "schedule.add",
                        changed: "your calendar",
                        before: Value::Null,
                        after,
                        undo,
                    })
                })
                .await
            }
            ScheduleCommand::Move { id, when, flags } => {
                let args = json!({ "entry": id, "at": when.at, "tz": when.tz });
                self.perform("schedule.move", args, &flags, async {
                    let start = start_time(&when)?;
                    let item = self.entry_by_id(&id).await?;
                    let before = entry(&item)?;
                    let after = if flags.dry_run {
                        json!({ "id": null, "ride_id": item.ride_id(), "scheduled_start_time": start.to_string() })
                    } else {
                        self.sending();
                        entry(&self.ctx.client.reschedule(&item, start).await?)?
                    };
                    let undo = match (after["id"].as_str(), item.scheduled_start_time) {
                        (Some(new), Some(old)) => {
                            Some(format!("spinstack schedule move {new} --at {old}"))
                        }
                        _ => None,
                    };
                    Ok(Report {
                        action: "schedule.move",
                        changed: "your calendar (the entry gets a new id)",
                        before,
                        after,
                        undo,
                    })
                })
                .await
            }
            ScheduleCommand::Remove { id, flags } => {
                let args = json!({ "entry": id });
                self.perform("schedule.remove", args, &flags, async {
                    let item = self.entry_by_id(&id).await?;
                    let before = entry(&item)?;
                    if !flags.dry_run {
                        self.sending();
                        self.ctx.client.unschedule(&item).await?;
                    }
                    let undo = match (item.ride_id(), item.scheduled_start_time) {
                        (Some(ride), Some(at)) => {
                            Some(format!("spinstack schedule add {ride} --at {at}"))
                        }
                        _ => None,
                    };
                    Ok(Report {
                        action: "schedule.remove",
                        changed: "your calendar",
                        before,
                        after: Value::Null,
                        undo,
                    })
                })
                .await
            }
        }
    }

    async fn entry_by_id(&self, id: &str) -> Result<ScheduledClass, CliError> {
        self.ctx
            .client
            .scheduled_class(&ScheduledItemId::new(id))
            .await?
            .ok_or_else(|| spinstack::Error::NotFound.into())
    }

    /// Runs one write: refused in read-only mode before anything else
    /// (input included), then recorded in the audit log whatever the
    /// outcome, then reported. An error after the write request was sent
    /// is marked `"write_state": "unknown"`, so it is not blindly retried.
    async fn perform(
        &self,
        action: &'static str,
        args: Value,
        flags: &WriteFlags,
        body: impl Future<Output = Result<Report, CliError>>,
    ) -> Result<(), CliError> {
        if self.read_only {
            self.audit(action, &args, flags.dry_run, "refused_read_only", false);
            return Err(CliError::new(
                exit::WRITE_NOT_ALLOWED,
                "write_not_allowed",
                format!("{action} refused: read-only mode is on"),
            )
            .with("action", action)
            .with(
                "hint",
                "read-only mode (--read-only, or \"read_only\": true in the settings) refuses \
                 every write; stop and ask the user",
            ));
        }
        let result = body.await;
        let uncertain = self.sent.get()
            && result
                .as_ref()
                .is_err_and(|err| UNCERTAIN_AFTER_SEND.contains(&err.kind()));
        let outcome = match (&result, flags.dry_run) {
            (Ok(_), true) => "dry_run",
            (Ok(_), false) => "ok",
            (Err(err), _) => err.kind(),
        };
        self.audit(action, &args, flags.dry_run, outcome, uncertain);
        let report = result.map_err(|err| {
            if uncertain {
                err.with("write_state", "unknown").with(
                    "hint",
                    "the write was sent but could not be read back, so it may have \
                     taken effect: read the state again (`stack show`, `schedule list`, \
                     `classes get`) before retrying; do not repeat it blindly",
                )
            } else {
                err
            }
        })?;
        let performed = !flags.dry_run;
        let mut write = json!({
            "performed": performed,
            "action": report.action,
            "changed": report.changed,
            "before": report.before,
            "after": report.after,
            // The library reads every write back before it returns.
            "verified": if performed { json!(true) } else { Value::Null },
            "undo": report.undo,
        });
        if !performed {
            write["dry_run"] = json!(true);
        }
        self.ctx
            .out
            .write_report(&json!({ "write": write }), performed);
        Ok(())
    }

    /// Appends one line to the audit log: when, what, with which ids, and
    /// how it ended. Never a secret or a response body. A log that cannot
    /// be written is not an error: the write itself already happened.
    fn audit(&self, action: &str, args: &Value, dry_run: bool, outcome: &str, uncertain: bool) {
        let mut line = json!({
            "at": Timestamp::now().to_string(),
            "action": action,
            "args": args,
            "dry_run": dry_run,
            "outcome": outcome,
        });
        if uncertain {
            line["write_state"] = json!("unknown");
        }
        // One write call per line: with O_APPEND, lines from processes
        // writing at once do not interleave.
        let mut text = line.to_string();
        text.push('\n');
        let path = self.paths.state_dir.join("audit.jsonl");
        if paths::private_dir(&self.paths.state_dir).is_err() {
            return;
        }
        let mut options = std::fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        if let Ok(mut file) = options.open(path) {
            let _ = file.write_all(text.as_bytes());
        }
    }
}

/// `show`, `list` and `get` are reads; the dispatcher sends them there.
fn unreachable_read() -> Result<(), CliError> {
    Err(CliError::internal("a read reached the write handler"))
}

/// Whole-state writes need `--yes`, unless only rehearsed.
fn confirm(yes: bool, flags: &WriteFlags, what: &str) -> Result<(), CliError> {
    if yes || flags.dry_run {
        Ok(())
    } else {
        Err(CliError::invalid_input(
            "--yes",
            format!("this {what}: add --yes to confirm, or --dry-run to see the change first"),
        ))
    }
}

fn ids(stack: &spinstack::Stack) -> Vec<RideId> {
    stack.ride_ids().into_iter().cloned().collect()
}

fn stack_report(action: &'static str, before: &[RideId], after: &[RideId]) -> Report {
    let undo = if before == after {
        None
    } else if before.is_empty() {
        Some("spinstack stack clear --yes".to_owned())
    } else {
        let list: Vec<&str> = before.iter().map(RideId::as_str).collect();
        Some(format!("spinstack stack set {} --yes", list.join(" ")))
    };
    Report {
        action,
        changed: "your Stack",
        before: json!(before),
        after: json!(after),
        undo,
    }
}

/// A calendar entry with its default fields and ride id.
fn entry(class: &ScheduledClass) -> Result<Value, CliError> {
    let mut value = crate::view::json(class)?;
    value["ride_id"] = crate::view::json(&class.ride_id())?;
    let mut values = [value];
    Fields::Default.apply(catalog::SCHEDULE, &mut values)?;
    let [value] = values;
    Ok(value)
}

/// `--at` as a timestamp: with an offset as given, or local in `--tz`
/// (default: this machine's zone). Must be in the future.
fn start_time(when: &When) -> Result<Timestamp, CliError> {
    let at = if let Ok(at) = when.at.parse::<Timestamp>() {
        at
    } else {
        let civil: jiff::civil::DateTime = when.at.parse().map_err(|_| {
            CliError::invalid_input(
                "--at",
                "not a time: use 2026-12-14T07:00 (local, see --tz) or 2026-12-14T07:00:00-05:00",
            )
        })?;
        let zone = match &when.tz {
            Some(name) => jiff::tz::TimeZone::get(name).map_err(|_| {
                CliError::invalid_input("--tz", format!("unknown time zone `{name}`"))
            })?,
            None => jiff::tz::TimeZone::system(),
        };
        zone.to_timestamp(civil)
            .map_err(|err| CliError::invalid_input("--at", err))?
    };
    if at <= Timestamp::now() {
        return Err(CliError::invalid_input("--at", "must be in the future"));
    }
    Ok(at)
}

/// Classes from `stack show`'s JSON, a write's `before`, or a list of ids.
fn classes_from(file: &str) -> Result<Vec<RideId>, CliError> {
    let text = if file == "-" {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
            .map_err(|err| CliError::local("reading stdin", &err))?;
        text
    } else {
        std::fs::read_to_string(file).map_err(|err| CliError::local("reading --from", &err))?
    };
    let bad = || {
        CliError::invalid_input(
            "--from",
            "expected `stack show` JSON, a write's output, or a JSON list of ride ids",
        )
    };
    let value: Value = serde_json::from_str(&text).map_err(|_| bad())?;
    let list = match &value {
        Value::Array(list) => list.clone(),
        Value::Object(map) if map.contains_key("items") => {
            map["items"].as_array().cloned().ok_or_else(bad)?
        }
        Value::Object(map) if map.contains_key("write") => value["write"]["before"]
            .as_array()
            .cloned()
            .ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    list.iter()
        .map(|item| {
            let text = match item {
                Value::String(text) => text.as_str(),
                Value::Object(map) => map
                    .get("ride_id")
                    .or_else(|| map.get("class_token"))
                    .and_then(Value::as_str)
                    .ok_or_else(bad)?,
                _ => return Err(bad()),
            };
            crate::args::parse_class(text).map_err(|why| CliError::invalid_input("--from", why))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R1: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1";
    const R2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb2";

    fn ride(id: &str) -> RideId {
        id.parse().unwrap()
    }

    #[test]
    fn stack_undo_restores_the_stack_before() {
        let report = stack_report("stack.add", &[ride(R1)], &[ride(R1), ride(R2)]);
        assert_eq!(
            report.undo.as_deref(),
            Some(format!("spinstack stack set {R1} --yes").as_str())
        );
        let from_empty = stack_report("stack.add", &[], &[ride(R1)]);
        assert_eq!(
            from_empty.undo.as_deref(),
            Some("spinstack stack clear --yes")
        );
        assert!(
            stack_report("stack.set", &[ride(R1)], &[ride(R1)])
                .undo
                .is_none()
        );
    }

    #[test]
    fn local_times_use_the_zone_and_the_past_is_refused() {
        let when = |at: &str, tz: Option<&str>| When {
            at: at.to_owned(),
            tz: tz.map(str::to_owned),
        };
        let utc = start_time(&when("2099-06-01T07:00:00Z", None)).unwrap();
        let toronto = start_time(&when("2099-06-01T07:00", Some("America/Toronto"))).unwrap();
        // Eastern daylight time is four hours behind UTC in June.
        assert_eq!(toronto.as_second() - utc.as_second(), 4 * 3600);
        assert!(start_time(&when("2000-01-01T07:00:00Z", None)).is_err());
        assert!(start_time(&when("tomorrow", None)).is_err());
        assert!(start_time(&when("2099-06-01T07:00", Some("Mars/Base"))).is_err());
    }

    #[test]
    fn whole_stack_writes_need_yes_unless_rehearsed() {
        let real = WriteFlags { dry_run: false };
        let rehearsal = WriteFlags { dry_run: true };
        assert!(confirm(false, &real, "empties your Stack").is_err());
        assert!(confirm(false, &rehearsal, "empties your Stack").is_ok());
        assert!(confirm(true, &real, "empties your Stack").is_ok());
    }

    #[test]
    fn classes_come_from_stack_show_a_write_or_a_list() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, value: Value| {
            let path = dir.path().join(name);
            std::fs::write(&path, value.to_string()).unwrap();
            path.to_string_lossy().into_owned()
        };
        let show = write(
            "show.json",
            json!({ "count": 2, "items": [ { "position": 1, "ride_id": R1 }, { "position": 2, "ride_id": R2 } ] }),
        );
        assert_eq!(classes_from(&show).unwrap(), [ride(R1), ride(R2)]);
        let output = write("write.json", json!({ "write": { "before": [R2, R1] } }));
        assert_eq!(classes_from(&output).unwrap(), [ride(R2), ride(R1)]);
        let list = write("list.json", json!([R1]));
        assert_eq!(classes_from(&list).unwrap(), [ride(R1)]);
        let junk = write("junk.json", json!({ "nope": 1 }));
        assert!(classes_from(&junk).is_err());
    }
}
