//! The local cache (ADR-0003 §8), run as a binary against a mock Peloton.

// Helpers outside `#[test]` functions are test code too.
#![allow(clippy::unwrap_used)]

mod common;

use std::path::Path;

use common::{PASSWORD, USER_ID, fixture, logged_in, run};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WORKOUT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1";

async fn requests_to(server: &MockServer, route: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == route)
        .count()
}

async fn serve_workouts(server: &MockServer) -> String {
    let route = format!("/api/user/{USER_ID}/workouts");
    Mock::given(method("GET"))
        .and(path(route.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("workouts_page.json")))
        .mount(server)
        .await;
    route
}

/// Every file under `dir`.
fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        let Ok(listing) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in listing.flatten() {
            if item.path().is_dir() {
                pending.push(item.path());
            } else {
                found.push(item.path());
            }
        }
    }
    found
}

#[tokio::test]
async fn a_repeated_read_comes_from_the_cache_and_fresh_skips_it() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let route = serve_workouts(&server).await;

    let first = run(home.path(), &server, &["workouts", "list"], "").await;
    assert_eq!(first.code, 0, "{}", first.stderr);
    assert!(first.json().get("cached_at").is_none());

    let second = run(home.path(), &server, &["workouts", "list"], "").await;
    assert_eq!(
        requests_to(&server, &route).await,
        1,
        "served from the cache"
    );
    assert!(second.json()["cached_at"].is_string());
    assert_eq!(first.json()["items"], second.json()["items"]);

    let fresh = run(home.path(), &server, &["workouts", "list", "--fresh"], "").await;
    assert_eq!(requests_to(&server, &route).await, 2);
    assert!(fresh.json().get("cached_at").is_none());

    // A different page is a different request.
    run(
        home.path(),
        &server,
        &["workouts", "list", "--page", "1"],
        "",
    )
    .await;
    assert_eq!(requests_to(&server, &route).await, 3);
}

#[tokio::test]
async fn a_finished_workout_is_kept_and_one_in_progress_is_not() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let finished = format!("/api/workout/{WORKOUT}");
    Mock::given(method("GET"))
        .and(path(finished.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": WORKOUT, "user_id": USER_ID, "status": "COMPLETE" })),
        )
        .mount(&server)
        .await;
    let live_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa2";
    let live = format!("/api/workout/{live_id}");
    Mock::given(method("GET"))
        .and(path(live.as_str()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({ "id": live_id, "user_id": USER_ID, "status": "IN_PROGRESS" }),
            ),
        )
        .mount(&server)
        .await;

    for _ in 0..2 {
        assert_eq!(
            run(home.path(), &server, &["workouts", "get", WORKOUT], "")
                .await
                .code,
            0
        );
        assert_eq!(
            run(home.path(), &server, &["workouts", "get", live_id], "")
                .await
                .code,
            0
        );
    }

    assert_eq!(requests_to(&server, &finished).await, 1);
    assert_eq!(requests_to(&server, &live).await, 2);
}

#[tokio::test]
async fn a_finished_workouts_graph_is_kept() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/workout/{WORKOUT}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": WORKOUT, "user_id": USER_ID, "status": "COMPLETE" })),
        )
        .mount(&server)
        .await;
    let graph = format!("/api/workout/{WORKOUT}/performance_graph");
    Mock::given(method("GET"))
        .and(path(graph.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("performance_graph.json")))
        .mount(&server)
        .await;

    let first = run(home.path(), &server, &["workouts", "graph", WORKOUT], "").await;
    let second = run(home.path(), &server, &["workouts", "graph", WORKOUT], "").await;

    assert_eq!(first.code, 0, "{}", first.stderr);
    assert_eq!(requests_to(&server, &graph).await, 1);
    assert!(second.json()["cached_at"].is_string());
    // Another sampling interval is another request.
    run(
        home.path(),
        &server,
        &["workouts", "graph", WORKOUT, "--every", "5"],
        "",
    )
    .await;
    assert_eq!(requests_to(&server, &graph).await, 2);
}

#[tokio::test]
async fn the_stack_is_never_cached() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "viewUserStack": {
                "__typename": "StackResponseSuccess",
                "numClasses": 0,
                "totalTime": 0,
                "userStack": { "stackedClassList": [] },
            },
        }})))
        .mount(&server)
        .await;

    for _ in 0..2 {
        let show = run(home.path(), &server, &["stack", "show"], "").await;
        assert_eq!(show.code, 0, "{}", show.stderr);
        assert!(show.json().get("cached_at").is_none());
    }
    assert_eq!(requests_to(&server, "/graphql").await, 2);
}

#[tokio::test]
async fn cache_files_are_owner_only_and_hold_no_secret() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve_workouts(&server).await;
    run(home.path(), &server, &["workouts", "list"], "").await;
    run(home.path(), &server, &["me"], "").await;

    let cached = files(&home.path().join("cache"));
    assert_eq!(cached.len(), 2, "{cached:?}");
    for file in cached {
        let text = std::fs::read_to_string(&file).unwrap();
        for secret in [PASSWORD, "synthetic-access", "synthetic-refresh"] {
            assert!(!text.contains(secret), "{secret} in {file:?}");
        }
        assert!(!file.to_string_lossy().contains("rider"), "{file:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{file:?} is owner-only");
        }
    }
}

#[tokio::test]
async fn status_counts_entries_clear_empties_and_logout_removes_the_accounts_cache() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    serve_workouts(&server).await;
    run(home.path(), &server, &["workouts", "list"], "").await;

    let status = run(home.path(), &server, &["cache", "status"], "").await;
    assert_eq!(status.code, 0, "{}", status.stderr);
    assert_eq!(status.json()["entries"], 1);
    assert_eq!(status.json()["by_group"]["account"], 1);

    let clear = run(home.path(), &server, &["cache", "clear"], "").await;
    assert_eq!(clear.json()["cleared"], true);
    assert_eq!(
        run(home.path(), &server, &["cache", "status"], "")
            .await
            .json()["entries"],
        0
    );

    run(home.path(), &server, &["workouts", "list"], "").await;
    let logout = run(home.path(), &server, &["auth", "logout"], "").await;
    assert_eq!(logout.json()["removed"], json!(["tokens", "cache"]));
    assert_eq!(
        files(&home.path().join("cache")),
        Vec::<std::path::PathBuf>::new()
    );
}

#[tokio::test]
async fn another_account_does_not_see_the_first_ones_cache_which_goes() {
    let server = MockServer::start().await;
    let home = logged_in(&server).await;
    let route = serve_workouts(&server).await;
    run(home.path(), &server, &["workouts", "list"], "").await;
    let accounts = || std::fs::read_dir(home.path().join("cache")).map_or(0, Iterator::count);
    assert_eq!(accounts(), 1);

    let other = run(
        home.path(),
        &server,
        &[
            "auth",
            "login",
            "--username",
            "other@example.test",
            "--password-stdin",
        ],
        PASSWORD,
    )
    .await;
    assert_eq!(other.code, 0, "{}", other.stderr);
    // The first account's data does not stay behind on the machine.
    assert_eq!(other.json()["removed_previous"], json!(["previous cache"]));
    assert_eq!(accounts(), 0);
    let list = run(home.path(), &server, &["workouts", "list"], "").await;

    assert!(list.json().get("cached_at").is_none());
    assert_eq!(requests_to(&server, &route).await, 2);
}
