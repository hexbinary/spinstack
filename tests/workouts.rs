//! Typed reads: the account, workouts, classes, against synthetic fixtures.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use spinstack::auth::AuthConfig;
use spinstack::ids::WorkoutId;
use spinstack::store::{MemoryStore, TokenStore as _};
use spinstack::{Client, Error, TokenSet};
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER_ID: &str = "0123456789abcdef0123456789abcdef";

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

async fn client(server: &MockServer) -> Client {
    let store = MemoryStore::new();
    store
        .save(&TokenSet {
            access_token: SecretString::from("access-1"),
            refresh_token: Some(SecretString::from("refresh-1")),
            expires_at: Timestamp::now()
                .checked_add(SignedDuration::from_hours(48))
                .unwrap(),
        })
        .await
        .unwrap();
    let base = Url::parse(&server.uri()).unwrap();
    Client::builder(
        AuthConfig::new("test-client-id", "spinstack-tests/1.0").with_auth_base(base.clone()),
    )
    .api_base(base)
    .token_store(store)
    .pace(Duration::ZERO)
    .build()
    .unwrap()
}

async fn mount_me(server: &MockServer, body: Value) {
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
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
    assert!(instructor.extra.contains_key("fitness_disciplines"));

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
