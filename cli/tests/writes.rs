//! The write commands, run as a binary against a fake gateway that keeps
//! a Stack, a calendar and a bookmark, so the library's read-backs see
//! what the writes did. Every value is synthetic.

// Helpers outside `#[test]` functions are test code too.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{fixture, logged_in, run};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use spinstack::ids::{ClassToken, RideId};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const R1: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1";
const R2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb2";

fn token(ride: &str) -> String {
    ClassToken::from_ride(&ride.parse::<RideId>().unwrap()).to_string()
}

/// The gateway: a Stack of class tokens and a calendar of
/// `(id, token, start)`; moving an entry gives it a new id.
#[derive(Default)]
struct Gateway {
    stack: Mutex<Vec<String>>,
    calendar: Mutex<Vec<(String, String, Timestamp)>>,
    operations: Mutex<Vec<String>>,
}

impl Gateway {
    fn stack_json(&self) -> Value {
        let stack = self.stack.lock().unwrap();
        json!({
            "numClasses": stack.len(),
            "totalTime": 0,
            "userStack": { "stackedClassList": stack.iter().map(|t| json!({ "pelotonClassId": t })).collect::<Vec<_>>() },
        })
    }

    fn entry_json(id: &str, token: &str, start: Timestamp) -> Value {
        json!({
            "__typename": "ScheduledClass",
            "id": id,
            "scheduledStartTime": start.to_string(),
            "scheduledEndTime": start.checked_add(SignedDuration::from_mins(30)).unwrap().to_string(),
            "scheduleSource": "MEMBER",
            "isScheduled": true,
            "joinToken": token,
            "pelotonClass": { "id": token },
        })
    }

    fn operations(&self) -> Vec<String> {
        self.operations.lock().unwrap().clone()
    }
}

impl Respond for &'static Gateway {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let operation = body["operationName"].as_str().unwrap().to_owned();
        let vars = &body["variables"];
        self.operations.lock().unwrap().push(operation.clone());
        let data = match operation.as_str() {
            "ViewUserStack" => json!({ "viewUserStack": self.stack_json() }),
            "ModifyStack" => {
                let list = vars["input"]["pelotonClassIdList"].as_array().unwrap();
                // As the live gateway: two or more classes are ignored.
                if list.len() <= 1 {
                    *self.stack.lock().unwrap() = list
                        .iter()
                        .map(|t| t.as_str().unwrap().to_owned())
                        .collect();
                }
                json!({ "modifyStack": self.stack_json() })
            }
            "AddClassToStack" => {
                let token = vars["input"]["pelotonClassId"].as_str().unwrap().to_owned();
                self.stack.lock().unwrap().push(token);
                json!({ "addClassToStack": self.stack_json() })
            }
            "UserScheduledItemsList" => {
                let from: Timestamp = vars["startTime"].as_str().unwrap().parse().unwrap();
                let to: Timestamp = vars["endTime"].as_str().unwrap().parse().unwrap();
                let items: Vec<Value> = self
                    .calendar
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, _, start)| *start >= from && *start <= to)
                    .map(|(id, token, start)| Gateway::entry_json(id, token, *start))
                    .collect();
                json!({ "userScheduledItemsList": {
                    "__typename": "YourScheduleItemList",
                    "yourScheduleItems": items,
                }})
            }
            "AddClassToSchedule" => {
                let mut calendar = self.calendar.lock().unwrap();
                let id = format!("entry-{}", calendar.len() + 1);
                let token = vars["input"]["id"].as_str().unwrap().to_owned();
                let start: Timestamp = vars["input"]["scheduledStartTime"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                calendar.push((id.clone(), token.clone(), start));
                json!({ "addClassToSchedule": Gateway::entry_json(&id, &token, start) })
            }
            "ScheduledClass" => {
                let id = vars["id"].as_str().unwrap();
                match self
                    .calendar
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(i, _, _)| i == id)
                {
                    Some((id, token, start)) => {
                        json!({ "scheduledClass": Gateway::entry_json(id, token, *start) })
                    }
                    None => {
                        json!({ "scheduledClass": { "__typename": "ScheduledClassDoesNotExistError" } })
                    }
                }
            }
            "RescheduleClass" => {
                let id = vars["input"]["id"].as_str().unwrap();
                let start: Timestamp = vars["input"]["scheduledStartTime"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut calendar = self.calendar.lock().unwrap();
                let index = calendar.iter().position(|(i, _, _)| i == id).unwrap();
                let moved = (format!("{id}-moved"), calendar[index].1.clone(), start);
                let answer = Gateway::entry_json(&moved.0, &moved.1, moved.2);
                calendar[index] = moved;
                json!({ "rescheduleClass": answer })
            }
            "RemoveClassFromSchedule" => {
                let id = vars["id"].as_str().unwrap();
                let mut calendar = self.calendar.lock().unwrap();
                let index = calendar.iter().position(|(i, _, _)| i == id).unwrap();
                let (id, token, start) = calendar.remove(index);
                json!({ "removeClassFromSchedule": Gateway::entry_json(&id, &token, start) })
            }
            other => panic!("unexpected operation {other}"),
        };
        ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
    }
}

/// A bookmark on one class: the details endpoint reports it, the
/// favorites endpoints change it.
struct Bookmark(&'static AtomicBool);

impl Respond for Bookmark {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        match request.url.path() {
            "/api/favorites/create" => self.0.store(true, Ordering::SeqCst),
            "/api/favorites/delete" => self.0.store(false, Ordering::SeqCst),
            _ => {
                let mut details = fixture("class_details.json");
                details["ride"]["is_favorite"] = json!(self.0.load(Ordering::SeqCst));
                return ResponseTemplate::new(200).set_body_json(details);
            }
        }
        ResponseTemplate::new(200).set_body_json(json!({}))
    }
}

async fn setup() -> (MockServer, &'static Gateway, tempfile::TempDir) {
    let server = MockServer::start().await;
    let gateway: &'static Gateway = Box::leak(Box::default());
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(gateway)
        .mount(&server)
        .await;
    let home = logged_in(&server).await;
    (server, gateway, home)
}

/// `undo` from a write's output, run as the next command.
fn undo_args(report: &Value) -> Vec<String> {
    let undo = report["write"]["undo"].as_str().unwrap();
    undo.split_whitespace().skip(1).map(str::to_owned).collect()
}

fn audit(home: &Path) -> Vec<Value> {
    std::fs::read_to_string(home.join("state/audit.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn in_days(days: i64) -> Timestamp {
    let now = Timestamp::from_second(Timestamp::now().as_second()).unwrap();
    now.checked_add(SignedDuration::from_hours(24 * days))
        .unwrap()
}

#[tokio::test]
async fn stack_add_reports_before_after_and_an_undo_that_works() {
    let (server, gateway, home) = setup().await;
    gateway.stack.lock().unwrap().push(token(R2));

    let add = run(home.path(), &server, &["stack", "add", R1], "").await;

    assert_eq!(add.code, 0, "{}", add.stderr);
    let report = add.json();
    let write = &report["write"];
    assert_eq!(write["performed"], true);
    assert_eq!(write["verified"], true);
    assert_eq!(write["action"], "stack.add");
    assert_eq!(write["changed"], "your Stack");
    assert_eq!(write["before"], json!([R2]));
    assert_eq!(write["after"], json!([R2, R1]));
    assert_eq!(write["undo"], format!("spinstack stack set {R2} --yes"));

    let args = undo_args(&report);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let undone = run(home.path(), &server, &args, "").await;
    assert_eq!(undone.code, 0, "{}", undone.stderr);
    assert_eq!(*gateway.stack.lock().unwrap(), [token(R2)]);

    let log = audit(home.path());
    assert_eq!(log.len(), 2);
    assert_eq!(log[0]["action"], "stack.add");
    assert_eq!(log[0]["outcome"], "ok");
    assert_eq!(log[0]["args"]["class"], R1);
    assert_eq!(log[1]["action"], "stack.set");
}

#[tokio::test]
async fn a_dry_run_reads_but_changes_nothing() {
    let (server, gateway, home) = setup().await;

    let dry = run(home.path(), &server, &["stack", "add", R1, "--dry-run"], "").await;

    assert_eq!(dry.code, 0, "{}", dry.stderr);
    let write = &dry.json()["write"];
    assert_eq!(write["performed"], false);
    assert_eq!(write["dry_run"], true);
    assert_eq!(write["verified"], Value::Null);
    assert_eq!(write["after"], json!([R1]));
    assert_eq!(gateway.operations(), ["ViewUserStack"]);
    assert_eq!(gateway.stack.lock().unwrap().len(), 0);
    assert_eq!(audit(home.path())[0]["outcome"], "dry_run");
}

#[tokio::test]
async fn replacing_or_emptying_the_stack_needs_yes() {
    let (server, gateway, home) = setup().await;

    for args in [&["stack", "set", R1][..], &["stack", "clear"][..]] {
        let refused = run(home.path(), &server, args, "").await;
        assert_eq!(refused.code, 2, "{args:?}");
        assert_eq!(refused.error()["flag"], "--yes");
    }
    assert_eq!(gateway.operations(), Vec::<String>::new(), "nothing sent");

    let set = run(home.path(), &server, &["stack", "set", R1, R2, "--yes"], "").await;
    assert_eq!(set.code, 0, "{}", set.stderr);
    assert_eq!(*gateway.stack.lock().unwrap(), [token(R1), token(R2)]);
    let clear = run(home.path(), &server, &["stack", "clear", "--yes"], "").await;
    assert_eq!(
        clear.json()["write"]["undo"],
        format!("spinstack stack set {R1} {R2} --yes")
    );
    assert_eq!(gateway.stack.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn stack_set_from_saved_stack_show_output_restores_it() {
    let (server, gateway, home) = setup().await;
    *gateway.stack.lock().unwrap() = vec![token(R2), token(R1)];
    let show = run(
        home.path(),
        &server,
        &["stack", "show", "--format", "json"],
        "",
    )
    .await;
    let saved = home.path().join("before.json");
    std::fs::write(&saved, &show.stdout).unwrap();
    gateway.stack.lock().unwrap().clear();

    let restore = run(
        home.path(),
        &server,
        &["stack", "set", "--from", saved.to_str().unwrap(), "--yes"],
        "",
    )
    .await;

    assert_eq!(restore.code, 0, "{}", restore.stderr);
    assert_eq!(*gateway.stack.lock().unwrap(), [token(R2), token(R1)]);
}

#[tokio::test]
async fn removing_a_class_not_in_the_stack_is_not_found() {
    let (server, _gateway, home) = setup().await;

    let remove = run(home.path(), &server, &["stack", "remove", R1], "").await;

    assert_eq!(remove.code, 6, "{}", remove.stderr);
    assert_eq!(audit(home.path())[0]["outcome"], "not_found");
}

#[tokio::test]
async fn read_only_refuses_every_write_before_any_request() {
    let (server, gateway, home) = setup().await;

    let refused = run(
        home.path(),
        &server,
        &["stack", "add", R1, "--read-only"],
        "",
    )
    .await;

    assert_eq!(refused.code, 7);
    let error = refused.error();
    assert_eq!(error["error"], "write_not_allowed");
    assert_eq!(error["action"], "stack.add");
    assert_eq!(gateway.operations(), Vec::<String>::new());
    assert_eq!(audit(home.path())[0]["outcome"], "refused_read_only");

    // The same from the settings file; reads still work.
    let settings = home.path().join("config.json");
    let mut config: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    config["read_only"] = json!(true);
    std::fs::write(&settings, config.to_string()).unwrap();
    assert_eq!(
        run(home.path(), &server, &["schedule", "remove", "entry-1"], "")
            .await
            .code,
        7
    );
    assert_eq!(
        run(home.path(), &server, &["stack", "show"], "").await.code,
        0
    );
}

#[tokio::test]
async fn schedule_add_move_and_remove_each_undoable() {
    let (server, gateway, home) = setup().await;
    let start = in_days(2);
    let later = in_days(3);

    let add = run(
        home.path(),
        &server,
        &["schedule", "add", R1, "--at", &start.to_string()],
        "",
    )
    .await;
    assert_eq!(add.code, 0, "{}", add.stderr);
    let write = &add.json()["write"];
    assert_eq!(write["after"]["id"], "entry-1");
    assert_eq!(write["after"]["ride_id"], R1);
    assert_eq!(write["after"]["scheduled_start_time"], start.to_string());
    assert_eq!(write["undo"], "spinstack schedule remove entry-1");

    let dry = run(
        home.path(),
        &server,
        &[
            "schedule",
            "move",
            "entry-1",
            "--at",
            &later.to_string(),
            "--dry-run",
        ],
        "",
    )
    .await;
    assert_eq!(dry.json()["write"]["performed"], false);
    assert!(!gateway.operations().contains(&"RescheduleClass".to_owned()));

    let moved = run(
        home.path(),
        &server,
        &["schedule", "move", "entry-1", "--at", &later.to_string()],
        "",
    )
    .await;
    assert_eq!(moved.code, 0, "{}", moved.stderr);
    let write = &moved.json()["write"];
    assert_eq!(write["before"]["id"], "entry-1");
    assert_eq!(write["after"]["id"], "entry-1-moved");
    assert_eq!(
        write["undo"],
        format!("spinstack schedule move entry-1-moved --at {start}")
    );

    let removed = run(
        home.path(),
        &server,
        &["schedule", "remove", "entry-1-moved"],
        "",
    )
    .await;
    assert_eq!(removed.code, 0, "{}", removed.stderr);
    assert_eq!(
        removed.json()["write"]["undo"],
        format!("spinstack schedule add {R1} --at {later}")
    );
    assert_eq!(gateway.calendar.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_time_in_the_past_or_unparseable_is_refused_before_any_request() {
    let (server, gateway, home) = setup().await;

    for at in ["2000-01-01T07:00:00Z", "next tuesday"] {
        let refused = run(
            home.path(),
            &server,
            &["schedule", "add", R1, "--at", at],
            "",
        )
        .await;
        assert_eq!(refused.code, 2, "{at}");
        assert_eq!(refused.error()["flag"], "--at");
    }
    assert_eq!(gateway.operations(), Vec::<String>::new());
}

#[tokio::test]
async fn a_bookmark_write_drops_cached_class_results() {
    let (server, _gateway, home) = setup().await;
    let flag: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let details = "/api/ride/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb9/details";
    for route in [details, "/api/favorites/create", "/api/favorites/delete"] {
        Mock::given(path(route))
            .respond_with(Bookmark(flag))
            .mount(&server)
            .await;
    }
    let ride = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb9";
    let count = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == details)
            .count()
    };

    run(home.path(), &server, &["classes", "get", ride], "").await;
    let before = count().await;
    let add = run(home.path(), &server, &["bookmarks", "add", ride], "").await;
    assert_eq!(add.code, 0, "{}", add.stderr);
    let write = &add.json()["write"];
    assert_eq!(write["before"]["bookmarked"], false);
    assert_eq!(write["after"]["bookmarked"], true);
    assert_eq!(write["undo"], format!("spinstack bookmarks remove {ride}"));

    let after_write = count().await;
    let get = run(home.path(), &server, &["classes", "get", ride], "").await;
    assert_eq!(
        count().await,
        after_write + 1,
        "the cached class was dropped"
    );
    assert!(after_write > before);
    assert_eq!(get.json()["ride"]["is_favorite"], true);
}

#[tokio::test]
async fn table_output_says_plainly_whether_the_account_changed() {
    let (server, _gateway, home) = setup().await;

    let dry = run(
        home.path(),
        &server,
        &["stack", "add", R1, "--dry-run", "--format", "table"],
        "",
    )
    .await;
    assert!(
        dry.stdout.starts_with("DRY RUN: NOTHING WAS CHANGED"),
        "{}",
        dry.stdout
    );
    let real = run(
        home.path(),
        &server,
        &["stack", "add", R1, "--format", "table"],
        "",
    )
    .await;
    assert!(
        real.stdout.starts_with("WROTE TO YOUR PELOTON ACCOUNT"),
        "{}",
        real.stdout
    );
}

#[tokio::test]
async fn write_help_opens_with_the_warning() {
    let (server, _gateway, home) = setup().await;

    for args in [
        &["stack", "set", "--help"][..],
        &["schedule", "move", "--help"][..],
        &["bookmarks", "add", "--help"][..],
    ] {
        let help = run(home.path(), &server, args, "").await;
        assert!(
            help.stdout.starts_with("WRITES TO YOUR PELOTON ACCOUNT"),
            "{args:?}: {}",
            help.stdout
        );
        assert!(
            help.stdout.contains("--dry-run") && help.stdout.contains("Undo"),
            "{args:?}"
        );
    }
    let top = run(home.path(), &server, &["stack", "--help"], "").await;
    assert!(
        top.stdout.contains("[writes] Replace your whole Stack"),
        "{}",
        top.stdout
    );
}

#[tokio::test]
async fn a_write_sent_but_not_read_back_says_its_state_is_unknown() {
    // The add goes through; every later request (the read-back) fails.
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let start = in_days(3);
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("AddClassToSchedule"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "addClassToSchedule": Gateway::entry_json("entry-1", &token(R1), start),
        } })))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(5)
        .mount(&server)
        .await;

    let added = run(
        home.path(),
        &server,
        &["schedule", "add", R1, "--at", &start.to_string()],
        "",
    )
    .await;

    assert_eq!(added.code, 9, "{}", added.stderr);
    let error = added.error();
    assert_eq!(error["error"], "upstream");
    assert_eq!(error["write_state"], "unknown");
    assert!(error["hint"].as_str().unwrap().contains("before retrying"));
    let log = audit(home.path());
    assert_eq!(log[0]["outcome"], "upstream");
    assert_eq!(log[0]["write_state"], "unknown");
}

#[tokio::test]
async fn a_failure_before_the_write_is_sent_is_not_uncertain() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let cleared = run(home.path(), &server, &["stack", "clear", "--yes"], "").await;

    assert_eq!(cleared.code, 9, "{}", cleared.stderr);
    assert!(cleared.error().get("write_state").is_none());
    assert!(audit(home.path())[0].get("write_state").is_none());
}

#[tokio::test]
async fn read_only_answers_before_input_checks_and_every_refusal_is_logged() {
    let (server, gateway, home) = setup().await;

    let read_only = run(home.path(), &server, &["stack", "clear", "--read-only"], "").await;
    assert_eq!(read_only.code, 7, "read-only first, not \"add --yes\"");

    let no_yes = run(home.path(), &server, &["stack", "clear"], "").await;
    assert_eq!(no_yes.code, 2);
    let past = run(
        home.path(),
        &server,
        &["schedule", "add", R1, "--at", "2000-01-01T07:00:00Z"],
        "",
    )
    .await;
    assert_eq!(past.code, 2);

    let log = audit(home.path());
    let outcomes: Vec<&str> = log.iter().map(|l| l["outcome"].as_str().unwrap()).collect();
    assert_eq!(
        outcomes,
        ["refused_read_only", "invalid_input", "invalid_input"]
    );
    assert_eq!(log[2]["args"]["at"], "2000-01-01T07:00:00Z");
    assert_eq!(gateway.operations(), Vec::<String>::new(), "nothing sent");
}
