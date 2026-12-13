//! The read commands, run as a binary against a mock Peloton serving the
//! library's synthetic fixtures.

// Helpers outside `#[test]` functions are test code too.
#![allow(clippy::unwrap_used)]

mod common;

use common::{USER_ID, fixture, logged_in, run};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WORKOUT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1";

async fn serve(server: &MockServer, route: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn keys(item: &Value) -> Vec<&str> {
    item.as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[tokio::test]
async fn workouts_list_prints_default_fields_and_how_to_get_the_next_page() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/user/{USER_ID}/workouts"),
        fixture("workouts_page.json"),
    )
    .await;

    let list = run(
        home.path(),
        &server,
        &["workouts", "list", "--limit", "2"],
        "",
    )
    .await;

    assert_eq!(list.code, 0, "{}", list.stderr);
    let page = list.json();
    assert_eq!(page["count"], 2);
    assert_eq!(page["total"], 42);
    assert_eq!(page["next"], "--page 1 --limit 2");
    let first = &page["items"][0];
    assert_eq!(first["id"], WORKOUT);
    for key in keys(first) {
        assert!(
            [
                "id",
                "start_time",
                "fitness_discipline",
                "status",
                "ride",
                "total_work",
                "calories"
            ]
            .contains(&key),
            "{key} is not a default field"
        );
    }
    assert!(
        keys(&first["ride"])
            .iter()
            .all(|k| ["title", "duration", "instructor"].contains(k))
    );
}

#[tokio::test]
async fn fields_pick_exactly_what_is_asked_for() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/user/{USER_ID}/workouts"),
        fixture("workouts_page.json"),
    )
    .await;

    let list = run(
        home.path(),
        &server,
        &["workouts", "list", "--fields", "id,ride.title"],
        "",
    )
    .await;

    assert_eq!(list.code, 0, "{}", list.stderr);
    for item in list.json()["items"].as_array().unwrap() {
        assert_eq!(keys(item), ["id", "ride"]);
        assert!(keys(&item["ride"]).iter().all(|k| *k == "title"));
    }
}

#[tokio::test]
async fn an_unknown_field_exits_2_listing_the_valid_ones() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/user/{USER_ID}/workouts"),
        fixture("workouts_page.json"),
    )
    .await;

    let list = run(
        home.path(),
        &server,
        &["workouts", "list", "--fields", "id,titel"],
        "",
    )
    .await;

    assert_eq!(list.code, 2);
    let error = list.error();
    assert_eq!(error["flag"], "--fields");
    let valid: Vec<&str> = error["valid"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        valid.contains(&"start_time") && valid.contains(&"ride"),
        "{valid:?}"
    );
}

#[tokio::test]
async fn ndjson_prints_one_item_per_line_and_table_prints_rows() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/user/{USER_ID}/workouts"),
        fixture("workouts_page.json"),
    )
    .await;

    let nd = run(
        home.path(),
        &server,
        &["workouts", "list", "--format", "ndjson"],
        "",
    )
    .await;
    let lines: Vec<Value> = nd
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], WORKOUT);

    let table = run(
        home.path(),
        &server,
        &["workouts", "list", "--format", "table"],
        "",
    )
    .await;
    let header = table.stdout.lines().next().unwrap();
    assert!(
        header.contains("ride.title") && header.contains("start_time"),
        "{header}"
    );
    assert!(table.stdout.contains("next: --page 1"), "{}", table.stdout);
}

#[tokio::test]
async fn the_graph_leaves_out_samples_unless_asked() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/workout/{WORKOUT}"),
        json!({ "id": WORKOUT, "user_id": USER_ID }),
    )
    .await;
    serve(
        &server,
        &format!("/api/workout/{WORKOUT}/performance_graph"),
        fixture("performance_graph.json"),
    )
    .await;

    let summary = run(home.path(), &server, &["workouts", "graph", WORKOUT], "").await;
    assert_eq!(summary.code, 0, "{}", summary.stderr);
    let graph = summary.json();
    assert!(graph.get("seconds_since_pedaling_start").is_none());
    assert!(graph["metrics"][0].get("values").is_none());
    assert!(graph["metrics"][0]["slug"].is_string());
    assert!(graph["summaries"].is_array() && graph["segments"].is_array());

    let full = run(
        home.path(),
        &server,
        &["workouts", "graph", WORKOUT, "--samples"],
        "",
    )
    .await;
    let graph = full.json();
    assert!(graph["seconds_since_pedaling_start"].is_array());
    assert!(graph["metrics"][0]["values"].is_array());
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().any(|r| r.url.query() == Some("every_n=30")));
}

#[tokio::test]
async fn another_members_workout_is_not_found_exit_6() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve(
        &server,
        &format!("/api/workout/{WORKOUT}"),
        json!({ "id": WORKOUT, "user_id": "ffffffffffffffffffffffffffffffff" }),
    )
    .await;

    let get = run(home.path(), &server, &["workouts", "get", WORKOUT], "").await;

    assert_eq!(get.code, 6, "{}", get.stderr);
    assert_eq!(get.error()["error"], "not_found");
}

#[tokio::test]
async fn a_malformed_id_is_invalid_input_before_any_request() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let before = server.received_requests().await.unwrap().len();

    let get = run(home.path(), &server, &["workouts", "get", "not-an-id"], "").await;

    assert_eq!(get.code, 2);
    assert_eq!(get.error()["error"], "invalid_input");
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn class_search_resolves_an_instructor_name_and_attaches_instructors() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/instructor"))
        .and(query_param("page", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("instructors_page_0.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/instructor"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("instructors_page_1.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/ride/archived"))
        .and(query_param(
            "instructor_id",
            "cccccccccccccccccccccccccccccc01",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("classes_page.json")))
        .expect(1)
        .mount(&server)
        .await;

    let search = run(
        home.path(),
        &server,
        &[
            "classes",
            "search",
            "--discipline",
            "cycling",
            "--instructor",
            "synthetic instructor",
        ],
        "",
    )
    .await;

    assert_eq!(search.code, 0, "{}", search.stderr);
    let page = search.json();
    assert_eq!(
        page["items"][0]["instructor"]["name"],
        "Synthetic Instructor"
    );
    assert_eq!(page["next"], "--page 1");

    let ambiguous = run(
        home.path(),
        &server,
        &[
            "classes",
            "search",
            "--discipline",
            "cycling",
            "--instructor",
            "Synthetic",
        ],
        "",
    )
    .await;
    assert_eq!(ambiguous.code, 2);
    assert_eq!(ambiguous.error()["matches"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn instructors_page_locally_and_filter_by_discipline() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    for page in ["0", "1"] {
        Mock::given(method("GET"))
            .and(path("/api/instructor"))
            .and(query_param("page", page))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(fixture(&format!("instructors_page_{page}.json"))),
            )
            .mount(&server)
            .await;
    }

    let first = run(
        home.path(),
        &server,
        &["instructors", "list", "--limit", "1"],
        "",
    )
    .await;

    assert_eq!(first.code, 0, "{}", first.stderr);
    let page = first.json();
    assert_eq!(page["count"], 1);
    assert_eq!(page["total"], 2);
    assert_eq!(page["next"], "--page 1 --limit 1");
}

#[tokio::test]
async fn schedule_list_reads_the_calendar_with_ride_ids() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let token =
        spinstack::ids::ClassToken::from_ride(&"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1".parse().unwrap());
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "userScheduledItemsList": {
                "__typename": "YourScheduleItemList",
                "yourScheduleItems": [
                    {
                        "__typename": "ScheduledClass",
                        "id": "entry-1",
                        "scheduledStartTime": "2027-01-04T12:00:00Z",
                        "scheduledEndTime": "2027-01-04T12:30:00Z",
                        "scheduleSource": "MEMBER",
                        "isScheduled": true,
                        "joinToken": token.as_str(),
                        "pelotonClass": { "id": token.as_str() },
                    },
                    { "__typename": "ScheduledSession" },
                ],
            },
        }})))
        .mount(&server)
        .await;

    let list = run(
        home.path(),
        &server,
        &["schedule", "list", "--days", "30"],
        "",
    )
    .await;

    assert_eq!(list.code, 0, "{}", list.stderr);
    let page = list.json();
    assert_eq!(page["count"], 1);
    let entry = &page["items"][0];
    assert_eq!(entry["id"], "entry-1");
    assert_eq!(entry["ride_id"], "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1");
    assert_eq!(entry["scheduled_start_time"], "2027-01-04T12:00:00Z");
}

#[tokio::test]
async fn reads_without_a_login_exit_3() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let list = run(home.path(), &server, &["workouts", "list"], "").await;

    assert_eq!(list.code, 3);
    assert_eq!(list.error()["error"], "login_required");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn schema_describes_every_command_and_matches_the_committed_copy() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let schema = run(home.path(), &server, &["schema"], "").await;

    assert_eq!(schema.code, 0, "{}", schema.stderr);
    let document = schema.json();
    let commands = document["commands"].as_array().unwrap();
    let names: Vec<&str> = commands
        .iter()
        .map(|c| c["command"].as_str().unwrap())
        .collect();
    for expected in [
        "spinstack auth login",
        "spinstack workouts list",
        "spinstack workouts graph",
        "spinstack classes search",
        "spinstack schedule get",
        "spinstack schema",
    ] {
        assert!(
            names.contains(&expected),
            "{expected} missing from {names:?}"
        );
    }
    for command in commands {
        assert!(
            command["about"].as_str().is_some_and(|a| !a.is_empty()),
            "{command}"
        );
        let name = command["command"].as_str().unwrap();
        let writes = command["writes"] == true;
        let about = command["about"].as_str().unwrap();
        // A write is unmistakable: flagged, described, undoable.
        assert_eq!(writes, about.contains("[writes]"), "{name}: {about}");
        if writes {
            assert!(command["changes"].is_string(), "{name}");
            assert!(command["undo"].is_string(), "{name}");
            assert!(
                command["flags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["flag"] == "--dry-run"),
                "{name} has no --dry-run"
            );
        }
        // Fixed-shape reports print no data fields to choose from.
        let report = ["spinstack auth", "spinstack cache", "spinstack schema"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if !report && !writes {
            assert!(
                command["default_fields"].is_array(),
                "{name} has no default fields"
            );
            assert!(
                command["examples"]
                    .as_array()
                    .is_some_and(|e| !e.is_empty()),
                "{name}"
            );
        }
    }
    assert_eq!(document["exit_codes"].as_array().unwrap().len(), 11);
    let writes = commands.iter().filter(|c| c["writes"] == true).count();
    assert_eq!(
        writes, 9,
        "bookmarks add/remove, stack add/remove/set/clear, schedule add/move/remove"
    );

    // A changed command, flag or default shows up in review.
    let committed = format!("{}/tests/schema.json", env!("CARGO_MANIFEST_DIR"));
    let pretty = serde_json::to_string_pretty(&document).unwrap() + "\n";
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::write(&committed, &pretty).unwrap();
    }
    let expected = std::fs::read_to_string(&committed).unwrap_or_default();
    assert!(
        expected == pretty,
        "the schema changed: review it, then run `UPDATE_SCHEMA=1 cargo nextest run -p spinstack-cli schema`"
    );
}
