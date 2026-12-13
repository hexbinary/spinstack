//! The class library: search, details, instructors, filters, against
//! synthetic fixtures.

mod common;

use std::time::Duration;

use common::{client, fixture};
use serde_json::json;
use spinstack::classes::ClassSort;
use spinstack::ids::{ClassToken, RideId};
use spinstack::{ClassQuery, Error};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const R1: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb1";

#[tokio::test]
async fn a_search_sends_its_filters_and_decodes_the_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/ride/archived"))
        .and(query_param("browse_category", "cycling"))
        .and(query_param("content_format", "audio,video"))
        .and(query_param("sort_by", "popularity"))
        .and(query_param("desc", "false"))
        .and(query_param("page", "2"))
        .and(query_param("limit", "3"))
        .and(query_param("duration", "1800"))
        .and(query_param(
            "instructor_id",
            "cccccccccccccccccccccccccccccc01",
        ))
        .and(query_param(
            "class_type_id",
            "eeeeeeeeeeeeeeeeeeeeeeeeeeeeee01",
        ))
        .and(query_param("is_favorite_ride", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("classes_page.json")))
        .expect(1)
        .mount(&server)
        .await;

    let query = ClassQuery::new("cycling")
        .duration(Duration::from_secs(30 * 60))
        .instructor("cccccccccccccccccccccccccccccc01")
        .class_type("eeeeeeeeeeeeeeeeeeeeeeeeeeeeee01")
        .favorites_only()
        .sort(ClassSort::Popularity, false)
        .page(2, 3);
    let page = client(&server).await.classes(&query).await.unwrap();

    assert_eq!(page.rides.len(), 3);
    assert_eq!((page.page_count, page.total), (Some(12), Some(24)));
    assert!(page.show_next);
    assert!(page.extra.contains_key("hide_explicit_rides"));

    let first = &page.rides[0];
    assert_eq!(first.id.as_str(), R1);
    assert_eq!(first.description.as_deref(), Some("A made-up class."));
    assert_eq!(first.is_favorite, Some(true));
    assert_eq!(first.class_type_ids, ["eeeeeeeeeeeeeeeeeeeeeeeeeeeeee01"]);
    assert!(first.instructor.is_none());
    let instructor = page.instructor_of(first).unwrap();
    assert_eq!(instructor.name.as_deref(), Some("Synthetic Instructor"));
    assert_eq!(instructor.fitness_disciplines, ["cycling", "strength"]);
    // Its instructor is not on the page; the third class has none.
    assert!(page.instructor_of(&page.rides[1]).is_none());
    assert!(page.instructor_of(&page.rides[2]).is_none());
}

#[tokio::test]
async fn a_default_search_leaves_optional_filters_out() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v2/ride/archived"))
        .and(query_param("sort_by", "original_air_time"))
        .and(query_param("desc", "true"))
        .and(query_param("page", "0"))
        .and(query_param("limit", "50"))
        .and(query_param_is_missing("duration"))
        .and(query_param_is_missing("instructor_id"))
        .and(query_param_is_missing("is_favorite_ride"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("classes_page.json")))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .await
        .classes(&ClassQuery::new("cycling"))
        .await
        .unwrap();
}

#[tokio::test]
async fn class_tokens_prefer_pelotons_own_and_fall_back_to_the_id() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v2/ride/archived"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("classes_page.json")))
        .mount(&server)
        .await;
    let page = client(&server)
        .await
        .classes(&ClassQuery::new("cycling"))
        .await
        .unwrap();

    // Peloton's token carries a home id the built one would not: kept as sent.
    let first = &page.rides[0];
    let token = first.class_token();
    assert_eq!(
        token.as_str(),
        first
            .join_tokens
            .as_ref()
            .unwrap()
            .on_demand
            .as_deref()
            .unwrap()
    );
    assert_ne!(token, ClassToken::from_ride(&first.id));
    assert_eq!(token.ride_id(), &first.id);

    // An unparseable token, and no token at all: built from the id.
    for ride in &page.rides[1..] {
        assert_eq!(ride.class_token(), ClassToken::from_ride(&ride.id));
    }
}

#[tokio::test]
async fn class_details_decode_cues_and_targets() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/ride/{R1}/details")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("class_details.json")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/ride/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb9/details"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let client = client(&server).await;

    let ride: RideId = R1.parse().unwrap();
    let details = client.class_details(&ride).await.unwrap();
    assert_eq!(details.ride.id, ride);
    assert_eq!(
        details.ride.instructor.as_ref().unwrap().name.as_deref(),
        Some("Synthetic Instructor")
    );
    assert_eq!(
        details.class_types[0].name.as_deref(),
        Some("Synthetic Type")
    );
    assert_eq!(details.is_power_zone_class, Some(false));
    let cue = &details.instructor_cues[0];
    assert_eq!(cue.offsets.map(|o| (o.start, o.end)), Some((0, 59)));
    let cadence = cue.cadence_range.unwrap();
    assert_eq!((cadence.lower, cadence.upper), (Some(80.0), Some(90.0)));
    let targets = details.target_metrics_data.as_ref().unwrap();
    assert_eq!(targets.target_metrics[0].metrics[0].name, "cadence");
    assert!(targets.extra.contains_key("total_expected_output"));
    // The playlist is not modelled.
    assert!(details.extra.contains_key("playlist"));

    let missing: RideId = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb9".parse().unwrap();
    let err = client.class_details(&missing).await.unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err:?}");
}

#[tokio::test]
async fn instructors_are_read_across_pages() {
    let server = MockServer::start().await;
    for page in [0, 1] {
        Mock::given(path("/api/instructor"))
            .and(query_param("limit", "500"))
            .and(query_param("page", page.to_string()))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(fixture(&format!("instructors_page_{page}.json"))),
            )
            .expect(1)
            .mount(&server)
            .await;
    }

    let instructors = client(&server).await.instructors().await.unwrap();
    let names: Vec<_> = instructors
        .iter()
        .map(|i| i.name.as_deref().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Synthetic Instructor", "Another Synthetic Instructor"]
    );
}

#[tokio::test]
async fn instructor_paging_stops_when_a_page_brings_no_one_new() {
    let server = MockServer::start().await;
    // A server that ignores `page` and always says there is more.
    let mut page = fixture("instructors_page_0.json");
    page["show_next"] = json!(true);
    Mock::given(method("GET"))
        .and(path("/api/instructor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page.clone()))
        .expect(2)
        .mount(&server)
        .await;

    let instructors =
        tokio::time::timeout(Duration::from_secs(5), client(&server).await.instructors())
            .await
            .expect("paging did not stop")
            .unwrap();
    assert_eq!(instructors.len(), page["data"].as_array().unwrap().len());
}

#[tokio::test]
async fn filters_decode_with_numeric_values_as_text() {
    let server = MockServer::start().await;
    Mock::given(path("/api/ride/filters"))
        .and(query_param("library_type", "on_demand"))
        .and(query_param("browse_category", "cycling"))
        .and(query_param("include_icon_images", "false"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("class_filters.json")))
        .expect(1)
        .mount(&server)
        .await;

    let filters = client(&server)
        .await
        .class_filters("cycling")
        .await
        .unwrap();
    let duration = &filters.filters[0];
    assert_eq!(duration.name, "duration");
    assert_eq!(duration.kind.as_deref(), Some("single"));
    let values: Vec<_> = duration.values.iter().map(|v| v.value.as_str()).collect();
    assert_eq!(values, ["1200", "1800"]);
    let sort = filters.sorts[0].value.as_ref().unwrap();
    assert_eq!((sort.sort.as_str(), sort.desc), ("original_air_time", true));
}

#[tokio::test]
async fn a_class_without_an_id_names_where() {
    let server = MockServer::start().await;
    let mut page = fixture("classes_page.json");
    page["data"][2] = json!({ "title": "no id" });
    Mock::given(path("/api/v2/ride/archived"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;

    let err = client(&server)
        .await
        .classes(&ClassQuery::new("cycling"))
        .await
        .unwrap_err();
    let Error::Decode { path } = &err else {
        panic!("expected Decode, got {err:?}");
    };
    assert!(path.starts_with("data[2]"), "{path}");
}

#[tokio::test]
async fn a_page_carries_the_library_vocabulary() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v2/ride/archived"))
        .and(query_param("sort_by", "trending"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("classes_page.json")))
        .expect(1)
        .mount(&server)
        .await;

    let page = client(&server)
        .await
        .classes(&ClassQuery::new("cycling").sort(ClassSort::Trending, true))
        .await
        .unwrap();
    assert_eq!(page.browse_categories[0].slug, "cycling");
    assert_eq!(page.browse_categories[0].list_order, Some(1));
    assert_eq!(page.fitness_disciplines[1].id, "strength");
    assert_eq!(
        page.class_types[0].fitness_discipline.as_deref(),
        Some("cycling")
    );
    assert_eq!(page.class_types[0].is_active, Some(true));
}

async fn mount_details(server: &MockServer, bookmarked: bool) {
    let mut details = fixture("class_details.json");
    details["ride"]["is_favorite"] = json!(bookmarked);
    Mock::given(method("GET"))
        .and(path(format!("/api/ride/{R1}/details")))
        .respond_with(ResponseTemplate::new(200).set_body_json(details))
        .mount(server)
        .await;
}

#[tokio::test]
async fn bookmarking_is_read_back() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/favorites/create"))
        .and(wiremock::matchers::body_json(json!({ "ride_id": R1 })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    mount_details(&server, true).await;

    let ride: RideId = R1.parse().unwrap();
    client(&server).await.add_favorite(&ride).await.unwrap();
}

#[tokio::test]
async fn a_bookmark_the_class_does_not_show_is_not_reflected() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/favorites/delete"))
        .and(wiremock::matchers::body_json(json!({ "ride_id": R1 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    // Still bookmarked after the delete.
    mount_details(&server, true).await;

    let ride: RideId = R1.parse().unwrap();
    let err = client(&server)
        .await
        .remove_favorite(&ride)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
}
