//! The member's overview and achievements, and the library's vocabulary,
//! against synthetic fixtures.

mod common;

use common::{client, fixture};
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER_ID: &str = "0123456789abcdef0123456789abcdef";

async fn mount(server: &MockServer, route: &str, file: &str) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(file)))
        .expect(1)
        .mount(server)
        .await;
}

async fn mount_me(server: &MockServer) {
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": USER_ID })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_overview_decodes_streaks_records_and_counts() {
    let server = MockServer::start().await;
    mount_me(&server).await;
    mount(
        &server,
        &format!("/api/user/{USER_ID}/overview"),
        "overview.json",
    )
    .await;

    let overview = client(&server).await.overview().await.unwrap();

    let streaks = overview.streaks.as_ref().unwrap();
    assert_eq!(
        (
            streaks.current_daily,
            streaks.current_weekly,
            streaks.best_weekly
        ),
        (Some(2), Some(5), Some(12))
    );
    let cycling = &overview.personal_records[0];
    assert_eq!(cycling.slug, "cycling");
    let thirty = &cycling.records[0];
    assert_eq!(thirty.name.as_deref(), Some("30 min"));
    assert_eq!(
        (thirty.raw_value, thirty.value),
        (Some(360.75), Some(361.0))
    );
    assert_eq!(thirty.unit.as_deref(), Some("kj"));
    assert_eq!(
        thirty.workout().unwrap().as_str(),
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1"
    );
    // A record whose workout id is not a valid one still decodes.
    assert_eq!(cycling.records[1].workout(), None);

    let counts = overview.workout_counts.as_ref().unwrap();
    assert_eq!(counts.total_workouts, Some(42));
    assert_eq!(counts.workouts[1].slug, "yoga");
    let achievements = overview.achievement_counts.as_ref().unwrap();
    assert_eq!(achievements.total_count, Some(7));
    assert_eq!(
        achievements.achievements[0].template.name.as_deref(),
        Some("Synthetic Badge 1")
    );
    assert!(
        overview
            .extra
            .contains_key("first_party_or_partner_3p_workout_counts")
    );
}

#[tokio::test]
async fn achievements_come_by_category() {
    let server = MockServer::start().await;
    mount_me(&server).await;
    mount(
        &server,
        &format!("/api/user/{USER_ID}/achievements"),
        "achievements.json",
    )
    .await;

    let categories = client(&server).await.achievements().await.unwrap();
    assert_eq!(categories[0].slug, "synthetic_category");
    let earned: Vec<_> = categories[0]
        .achievements
        .iter()
        .map(|a| (a.template.slug.as_deref().unwrap(), a.count.unwrap()))
        .collect();
    assert_eq!(earned, [("synthetic_badge_1", 3), ("synthetic_badge_2", 0)]);
    assert_eq!(
        categories[0].achievements[0].caption.as_deref(),
        Some("Earned three times")
    );
}

#[tokio::test]
async fn browse_categories_are_listed() {
    let server = MockServer::start().await;
    Mock::given(path("/api/browse_categories"))
        .and(query_param("library_type", "on_demand"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("browse_categories.json")))
        .expect(1)
        .mount(&server)
        .await;

    let categories = client(&server).await.browse_categories().await.unwrap();
    let slugs: Vec<_> = categories.iter().map(|c| c.slug.as_str()).collect();
    assert_eq!(slugs, ["cycling", "yoga"]);
    assert!(categories[0].extra.contains_key("has_limited_rides"));
}

#[tokio::test]
async fn the_library_vocabulary_decodes_every_list() {
    let server = MockServer::start().await;
    mount(
        &server,
        "/api/ride/metadata_mappings",
        "library_metadata.json",
    )
    .await;

    let meta = client(&server).await.library_metadata().await.unwrap();
    assert_eq!(meta.class_types[0].is_active, Some(false));
    assert_eq!(
        meta.instructors[0].name.as_deref(),
        Some("Retired Synthetic Instructor")
    );
    assert_eq!(meta.fitness_disciplines[0].id, "cycling");
    assert_eq!(meta.equipment[0].slug.as_deref(), Some("synthetic_weights"));
    // Each list keys its values differently; all land in `key`.
    let keys = |labels: &[spinstack::classes::Label]| -> Vec<String> {
        labels.iter().map(|l| l.key.clone()).collect()
    };
    assert_eq!(keys(&meta.difficulty_levels), ["beginner"]);
    assert_eq!(keys(&meta.content_formats), ["audio"]);
    assert_eq!(keys(&meta.locales), ["en-US"]);
    assert_eq!(keys(&meta.device_type_display_names), ["home_bike_v1"]);
    assert_eq!(meta.locales[0].display_name.as_deref(), Some("English"));
    assert!(meta.extra.contains_key("content_focus_labels"));
}
