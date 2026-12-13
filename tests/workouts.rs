//! Typed reads: the account, workouts, classes, against synthetic fixtures.

mod common;

use common::{client, fixture};
use serde_json::{Value, json};
use spinstack::Error;
use spinstack::Timestamp;
use spinstack::ids::WorkoutId;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER_ID: &str = "0123456789abcdef0123456789abcdef";

async fn mount_me(server: &MockServer, body: Value) {
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

const OTHER_MEMBER: &str = "ffffffffffffffffffffffffffffffff";

/// `/api/workout/{id}` without joins, naming `owner`: what the client reads
/// to check a workout is the member's own.
async fn mount_owner(server: &MockServer, id: &str, owner: &str) {
    Mock::given(method("GET"))
        .and(path(format!("/api/workout/{id}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "id": id, "user_id": owner })),
        )
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_page_of_workouts_decodes_with_classes_and_instructors() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/user/{USER_ID}/workouts")))
        .and(query_param("joins", "ride,ride.instructor"))
        .and(query_param("page", "3"))
        .and(query_param("limit", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("workouts_page.json")))
        .expect(1)
        .mount(&server)
        .await;

    let page = client(&server).await.workouts(3, 2).await.unwrap();

    assert_eq!(page.workouts.len(), 2);
    assert_eq!(
        (page.page, page.page_count, page.total),
        (Some(0), Some(21), Some(42))
    );
    assert!(page.show_next);
    assert!(page.extra.contains_key("summary"));

    let done = &page.workouts[0];
    assert_eq!(done.id.as_str(), "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1");
    assert_eq!(done.user_id.as_ref().unwrap().as_str(), USER_ID);
    assert_eq!(done.fitness_discipline.as_deref(), Some("cycling"));
    assert_eq!(done.status.as_deref(), Some("COMPLETE"));
    assert_eq!(
        done.start_time,
        Some(Timestamp::from_second(1_800_000_005).unwrap())
    );
    assert_eq!(
        done.end_time,
        Some(Timestamp::from_second(1_800_001_805).unwrap())
    );
    assert_eq!(done.total_work, Some(360_000.5));
    assert_eq!(done.has_pedaling_metrics, Some(true));
    assert_eq!(done.extra["effort_zones"]["total_effort_points"], 40.5);

    let ride = done.ride.as_ref().unwrap();
    assert_eq!(ride.id.as_str(), "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1");
    assert_eq!(ride.title.as_deref(), Some("30 min Synthetic Ride"));
    assert_eq!(ride.duration, Some(1800));
    assert_eq!(ride.pedaling_start_offset, Some(60));
    assert_eq!(
        ride.original_air_time,
        Some(Timestamp::from_second(1_790_000_000).unwrap())
    );
    assert_eq!(ride.extra["is_archived"], true);
    let instructor = ride.instructor.as_ref().unwrap();
    assert_eq!(instructor.name.as_deref(), Some("Synthetic Instructor"));
    assert_eq!(instructor.fitness_disciplines, ["cycling", "strength"]);

    // In progress: no end, an integer total_work, no instructor.
    let running = &page.workouts[1];
    assert_eq!(running.end_time, None);
    assert_eq!(running.total_work, Some(0.0));
    assert_eq!(running.user_id, None);
    assert!(running.ride.as_ref().unwrap().instructor.is_none());
}

#[tokio::test]
async fn a_workout_with_a_bad_id_names_where() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    let mut page = fixture("workouts_page.json");
    page["data"][1]["ride"]["id"] = json!("not-an-id");
    Mock::given(path(format!("/api/user/{USER_ID}/workouts")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;

    let err = client(&server).await.workouts(0, 2).await.unwrap_err();
    let Error::Decode { path } = &err else {
        panic!("expected Decode, got {err:?}");
    };
    assert_eq!(path, "data[1].ride.id");
    assert!(!err.to_string().contains("not-an-id"));
}

#[tokio::test]
async fn one_workout_by_id() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    let workout = fixture("workouts_page.json")["data"][0].clone();
    Mock::given(method("GET"))
        .and(path("/api/workout/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1"))
        .and(query_param("joins", "ride,ride.instructor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(workout))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/workout/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa9"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let client = client(&server).await;

    let id: WorkoutId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1".parse().unwrap();
    let workout = client.workout(&id).await.unwrap();
    assert_eq!(workout.id, id);
    assert!(workout.ride.is_some());

    let missing: WorkoutId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa9".parse().unwrap();
    let err = client.workout(&missing).await.unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err:?}");
}

#[tokio::test]
async fn another_members_workout_is_not_found() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    let theirs = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa7";
    let ownerless = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa8";
    mount_owner(&server, theirs, OTHER_MEMBER).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/workout/{ownerless}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": ownerless })))
        .mount(&server)
        .await;
    let client = client(&server).await;

    for id in [theirs, ownerless] {
        let err = client.workout(&id.parse().unwrap()).await.unwrap_err();
        assert!(matches!(err, Error::NotFound), "{id}: {err:?}");
        let err = client
            .performance_graph(&id.parse().unwrap(), 5)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::NotFound), "{id}: {err:?}");
    }
    // Their graph was never requested.
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests
            .iter()
            .all(|r| !r.url.path().ends_with("/performance_graph"))
    );
}

#[tokio::test]
async fn debug_output_never_shows_unmodelled_values() {
    let server = MockServer::start().await;
    mount_me(
        &server,
        json!({
            "id": USER_ID,
            "username": "synthetic_rider",
            "email": "rider@example.test",
            "phone_number": "+1-555-0100",
            "facebook_access_token": "synthetic-third-party-token",
        }),
    )
    .await;

    let me = client(&server).await.me().await.unwrap();
    let shown = format!("{me:?}");
    assert!(shown.contains("facebook_access_token"), "{shown}");
    for value in [
        "synthetic-third-party-token",
        "rider@example.test",
        "+1-555-0100",
    ] {
        assert!(!shown.contains(value), "{value} in {shown}");
    }
    // Still there for a caller who asks.
    assert_eq!(me.extra["email"], "rider@example.test");
}

#[tokio::test]
async fn a_performance_graph_decodes_samples_summaries_and_targets() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    mount_owner(&server, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1", USER_ID).await;
    Mock::given(method("GET"))
        .and(path(
            "/api/workout/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1/performance_graph",
        ))
        .and(query_param("every_n", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("performance_graph.json")))
        .expect(1)
        .mount(&server)
        .await;

    let id: WorkoutId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1".parse().unwrap();
    let graph = client(&server)
        .await
        .performance_graph(&id, 5)
        .await
        .unwrap();

    assert_eq!(graph.duration, Some(30));
    assert_eq!(graph.seconds_since_pedaling_start, [0, 5, 10, 15, 20, 25]);
    let output = graph.metric("output").unwrap();
    assert_eq!(output.display_unit.as_deref(), Some("watts"));
    assert_eq!(output.max_value, Some(210.0));
    assert_eq!(
        output.values.len(),
        graph.seconds_since_pedaling_start.len()
    );
    assert_eq!(graph.metric("speed").unwrap().values[3], Some(21.25));
    // A gap in the heart-rate samples stays a gap.
    let heart_rate = graph.metric("heart_rate").unwrap();
    assert_eq!(heart_rate.values[2], None);
    assert!(heart_rate.extra.contains_key("zones"));
    assert!(graph.metric("cadence").is_none());

    assert_eq!(graph.summaries[1].slug, "distance");
    assert_eq!(graph.summaries[1].value, Some(0.15));
    assert_eq!(graph.average_summaries[0].value, Some(150.0));
    assert_eq!(graph.segments[1].name.as_deref(), Some("Ride"));
    assert_eq!(graph.segments[1].start_time_offset, Some(10));

    let targets = graph.target_metrics_performance_data.as_ref().unwrap();
    let first = &targets.target_metrics[0];
    assert_eq!(first.offsets.map(|o| (o.start, o.end)), Some((0, 9)));
    assert_eq!(first.metrics[0].name, "cadence");
    assert_eq!(
        (first.metrics[0].lower, first.metrics[0].upper),
        (Some(70.0), Some(80.0))
    );
    assert!(targets.extra.contains_key("time_in_metric"));
    assert!(graph.extra.contains_key("splits_data"));
}

#[tokio::test]
async fn a_performance_graph_needs_a_sampling_interval() {
    let server = MockServer::start().await;
    let id: WorkoutId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1".parse().unwrap();
    let err = client(&server)
        .await
        .performance_graph(&id, 0)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRequest { .. }), "{err:?}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_metric_without_a_slug_names_where() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    mount_owner(&server, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1", USER_ID).await;
    let mut graph = fixture("performance_graph.json");
    graph["metrics"][2].as_object_mut().unwrap().remove("slug");
    Mock::given(path(
        "/api/workout/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1/performance_graph",
    ))
    .respond_with(ResponseTemplate::new(200).set_body_json(graph))
    .mount(&server)
    .await;

    let id: WorkoutId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1".parse().unwrap();
    let err = client(&server)
        .await
        .performance_graph(&id, 1)
        .await
        .unwrap_err();
    let Error::Decode { path } = &err else {
        panic!("expected Decode, got {err:?}");
    };
    assert!(path.starts_with("metrics[2]"), "{path}");
}

#[tokio::test]
async fn serializing_uses_rust_field_names_and_leaves_out_unmodelled_fields() {
    let server = MockServer::start().await;
    mount_me(&server, json!({ "id": USER_ID })).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/user/{USER_ID}/workouts")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("workouts_page.json")))
        .mount(&server)
        .await;

    let page = client(&server).await.workouts(0, 2).await.unwrap();
    let value = serde_json::to_value(&page).unwrap();

    // `data` in Peloton's response, `workouts` here; no `extra` anywhere.
    assert!(value["workouts"].is_array(), "{value}");
    assert!(value.get("data").is_none());
    let text = value.to_string();
    assert!(!text.contains("\"extra\""), "{text}");
    // A field the types do not model (the page's `summary`) is left out.
    assert!(value.get("summary").is_none());
    assert_eq!(
        value["workouts"][0]["id"],
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1"
    );
}
