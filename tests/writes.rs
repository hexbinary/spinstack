//! The Stack and the schedule against a fake gateway that keeps state, can
//! ignore writes while answering success (as the real one does), and can
//! refuse. Every value is synthetic.

mod common;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use common::builder;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use spinstack::ids::{ClassToken, RideId};
use spinstack::{Client, Error};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn token(n: u8) -> ClassToken {
    let ride: RideId = format!("{:032x}", 0xbb00 + u32::from(n)).parse().unwrap();
    ClassToken::from_ride(&ride)
}

fn at(hours_from_now: i64) -> Timestamp {
    // Whole seconds, as the gateway keeps them.
    let now = Timestamp::from_second(Timestamp::now().as_second()).unwrap();
    now.checked_add(SignedDuration::from_hours(hours_from_now))
        .unwrap()
}

struct Item {
    id: String,
    token: String,
    start: Timestamp,
}

#[derive(Default)]
struct Gateway {
    stack: Mutex<Vec<String>>,
    calendar: Mutex<Vec<Item>>,
    operations: Mutex<Vec<String>>,
    /// Answer success without applying writes.
    ignore_writes: AtomicBool,
    /// Refuse every attempt to schedule.
    refuse_scheduling: AtomicBool,
    /// Answer every request with GraphQL errors.
    errors: AtomicBool,
    /// On a move, add the moved entry but leave the old one too.
    keep_old_on_move: AtomicBool,
    /// On a move, answer with the entry's own id and the new time, but
    /// change nothing.
    echo_move: AtomicBool,
    /// On scheduling, answer as asked but put the entry 30 minutes later.
    misplace: AtomicBool,
}

impl Gateway {
    fn stack_json(&self) -> Value {
        let stack = self.stack.lock().unwrap();
        json!({
            "numClasses": stack.len(),
            "totalTime": 0,
            "userStack": {
                "stackedClassList": stack.iter().map(|t| json!({ "pelotonClassId": t })).collect::<Vec<_>>(),
            },
        })
    }

    fn item_json(item: &Item) -> Value {
        json!({
            "__typename": "ScheduledClass",
            "id": item.id,
            "scheduledStartTime": item.start.to_string(),
            "scheduledEndTime": item.start.checked_add(SignedDuration::from_mins(30)).unwrap().to_string(),
            "scheduleSource": "MEMBER",
            "isScheduled": true,
            "joinToken": item.token,
            "pelotonClass": { "id": item.token },
        })
    }

    fn operations(&self) -> Vec<String> {
        self.operations.lock().unwrap().clone()
    }

    fn writes_apply(&self) -> bool {
        !self.ignore_writes.load(Ordering::SeqCst)
    }
}

impl Respond for &'static Gateway {
    // One flat arm per gateway operation: long, but splitting it would hide
    // the gateway's behaviour across functions.
    #[allow(clippy::too_many_lines)]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let operation = body["operationName"].as_str().unwrap_or("").to_owned();
        let vars = &body["variables"];
        self.operations.lock().unwrap().push(operation.clone());
        if self.errors.load(Ordering::SeqCst) {
            return ResponseTemplate::new(200).set_body_json(json!({
                "data": null,
                "errors": [{
                    "message": "Variable $input got invalid value synthetic-echoed-input",
                    "extensions": { "code": "BAD_USER_INPUT" },
                }],
            }));
        }
        let data = match operation.as_str() {
            "ViewUserStack" => json!({ "viewUserStack": self.stack_json() }),
            // As the live gateway does (docs/gateway.md): a list of no
            // class or one replaces the Stack; a longer list is ignored.
            "ModifyStack" => {
                let list = vars["input"]["pelotonClassIdList"].as_array().unwrap();
                if self.writes_apply() && list.len() <= 1 {
                    *self.stack.lock().unwrap() = list
                        .iter()
                        .map(|t| t.as_str().unwrap().to_owned())
                        .collect();
                }
                json!({ "modifyStack": self.stack_json() })
            }
            "AddClassToStack" => {
                if self.writes_apply() {
                    let token = vars["input"]["pelotonClassId"].as_str().unwrap().to_owned();
                    self.stack.lock().unwrap().push(token);
                }
                json!({ "addClassToStack": self.stack_json() })
            }
            "UserScheduledItemsList" => {
                let from: Timestamp = vars["startTime"].as_str().unwrap().parse().unwrap();
                let to: Timestamp = vars["endTime"].as_str().unwrap().parse().unwrap();
                let mut items: Vec<Value> = self
                    .calendar
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|item| item.start >= from && item.start <= to)
                    .map(Gateway::item_json)
                    .collect();
                // Another kind of calendar entry, which is not a class.
                items.push(json!({ "__typename": "ScheduledSession" }));
                json!({ "userScheduledItemsList": {
                    "__typename": "YourScheduleItemList",
                    "yourScheduleItems": items,
                }})
            }
            "AddClassToSchedule" => {
                if self.refuse_scheduling.load(Ordering::SeqCst) {
                    json!({ "addClassToSchedule": {
                        "__typename": "CannotScheduleClassError",
                        "message": "outside the window",
                    }})
                } else {
                    let mut calendar = self.calendar.lock().unwrap();
                    let mut item = Item {
                        id: format!("synthetic-item-{}", calendar.len() + 1),
                        token: vars["input"]["id"].as_str().unwrap().to_owned(),
                        start: vars["input"]["scheduledStartTime"]
                            .as_str()
                            .unwrap()
                            .parse()
                            .unwrap(),
                    };
                    let answer = Gateway::item_json(&item);
                    if self.misplace.load(Ordering::SeqCst) {
                        item.start = item
                            .start
                            .checked_add(SignedDuration::from_mins(30))
                            .unwrap();
                    }
                    if self.writes_apply() {
                        calendar.push(item);
                    }
                    json!({ "addClassToSchedule": answer })
                }
            }
            "ScheduledClass" => {
                let id = vars["id"].as_str().unwrap();
                let calendar = self.calendar.lock().unwrap();
                match calendar.iter().find(|item| item.id == id) {
                    Some(item) => json!({ "scheduledClass": Gateway::item_json(item) }),
                    None => json!({ "scheduledClass": {
                        "__typename": "ScheduledClassDoesNotExistError",
                    }}),
                }
            }
            // Moving an entry gives it a new id.
            "RescheduleClass" => {
                let input = &vars["input"];
                let id = input["id"].as_str().unwrap();
                let start: Timestamp = input["scheduledStartTime"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut calendar = self.calendar.lock().unwrap();
                if self.refuse_scheduling.load(Ordering::SeqCst) {
                    json!({ "rescheduleClass": { "__typename": "CannotScheduleClassError" } })
                } else if let Some(index) = calendar.iter().position(|item| item.id == id) {
                    if self.echo_move.load(Ordering::SeqCst) {
                        let echoed = Item {
                            id: id.to_owned(),
                            token: calendar[index].token.clone(),
                            start,
                        };
                        return ResponseTemplate::new(200).set_body_json(
                            json!({ "data": { "rescheduleClass": Gateway::item_json(&echoed) } }),
                        );
                    }
                    let moved = Item {
                        id: format!("{id}-moved"),
                        token: calendar[index].token.clone(),
                        start,
                    };
                    let answer = Gateway::item_json(&moved);
                    if self.keep_old_on_move.load(Ordering::SeqCst) {
                        calendar.push(moved);
                    } else if self.writes_apply() {
                        calendar[index] = moved;
                    }
                    json!({ "rescheduleClass": answer })
                } else {
                    json!({ "rescheduleClass": { "__typename": "ScheduledClassDoesNotExistError" } })
                }
            }
            "RemoveClassFromSchedule" => {
                let id = vars["id"].as_str().unwrap();
                let mut calendar = self.calendar.lock().unwrap();
                match calendar.iter().position(|item| item.id == id) {
                    Some(index) => {
                        let answer = Gateway::item_json(&calendar[index]);
                        if self.writes_apply() {
                            calendar.remove(index);
                        }
                        json!({ "removeClassFromSchedule": answer })
                    }
                    None => json!({ "removeClassFromSchedule": {
                        "__typename": "ScheduledClassDoesNotExistError",
                    }}),
                }
            }
            other => panic!("unexpected operation {other}"),
        };
        ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
    }
}

async fn setup() -> (MockServer, &'static Gateway, Client) {
    let server = MockServer::start().await;
    // Leaked so the responder can hold it for the server's lifetime: a test
    // process is short-lived.
    let gateway: &'static Gateway = Box::leak(Box::default());
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(gateway)
        .mount(&server)
        .await;
    let client = client_with_gateway(&server).await;
    (server, gateway, client)
}

async fn client_with_gateway(server: &MockServer) -> Client {
    let gateway = Url::parse(&server.uri()).unwrap().join("/graphql").unwrap();
    builder(server).await.gateway(gateway).build().unwrap()
}

#[tokio::test]
async fn set_stack_empties_then_adds_in_order_and_reads_back() {
    let (server, gateway, client) = setup().await;
    gateway.stack.lock().unwrap().push(token(9).to_string());

    let stack = client
        .set_stack(&[token(1), token(2), token(3)])
        .await
        .unwrap();

    assert_eq!(
        stack.ride_ids(),
        [token(1).ride_id(), token(2).ride_id(), token(3).ride_id()]
    );
    assert_eq!(
        gateway.operations(),
        [
            "ModifyStack",
            "AddClassToStack",
            "AddClassToStack",
            "AddClassToStack",
            "ViewUserStack"
        ]
    );
    // Never a multi-class list, which the gateway ignores; tokens sent
    // exactly, with the bearer token.
    let requests = server.received_requests().await.unwrap();
    let modify: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        modify["variables"]["input"]["pelotonClassIdList"],
        json!([])
    );
    let add: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(
        add["variables"]["input"]["pelotonClassId"],
        token(1).as_str()
    );
    assert_eq!(
        requests[1].headers.get("authorization").unwrap(),
        "Bearer access-1"
    );

    // An empty list empties it.
    assert_eq!(client.set_stack(&[]).await.unwrap().classes.len(), 0);
}

#[tokio::test]
async fn add_and_clear_are_read_back() {
    let (_server, gateway, client) = setup().await;

    let stack = client.add_to_stack(&token(1)).await.unwrap();
    assert_eq!(stack.ride_ids(), [token(1).ride_id()]);
    assert_eq!(stack.num_classes, Some(1));

    client.clear_stack().await.unwrap();
    assert_eq!(client.stack().await.unwrap().classes.len(), 0);
    assert_eq!(
        gateway.operations(),
        [
            "AddClassToStack",
            "ViewUserStack",
            "ModifyStack",
            "ViewUserStack",
            "ViewUserStack"
        ]
    );
}

#[tokio::test]
async fn stack_writes_the_gateway_ignored_are_not_reflected() {
    let (_server, gateway, client) = setup().await;
    gateway.stack.lock().unwrap().push(token(9).to_string());
    gateway.ignore_writes.store(true, Ordering::SeqCst);

    let err = client.add_to_stack(&token(1)).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
    let err = client.clear_stack().await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
    let err = client.set_stack(&[token(1)]).await.unwrap_err();
    let Error::NotReflected { expected, found } = &err else {
        panic!("expected NotReflected, got {err:?}");
    };
    assert_eq!(expected, &format!("[{}]", token(1).ride_id()));
    assert_eq!(found, &format!("[{}]", token(9).ride_id()));
}

#[tokio::test]
async fn graphql_errors_carry_codes_not_messages() {
    let (_server, gateway, client) = setup().await;
    gateway.errors.store(true, Ordering::SeqCst);

    let err = client.stack().await.unwrap_err();
    let Error::GraphQl { codes } = &err else {
        panic!("expected GraphQl, got {err:?}");
    };
    assert_eq!(codes, &["BAD_USER_INPUT"]);
    assert!(!format!("{err:?} {err}").contains("synthetic-echoed-input"));
}

#[tokio::test]
async fn an_unreadable_stacked_token_names_where() {
    let (_server, gateway, client) = setup().await;
    gateway
        .stack
        .lock()
        .unwrap()
        .push("bm90LWEtdG9rZW4=".to_owned());

    let err = client.stack().await.unwrap_err();
    let Error::Decode { path } = &err else {
        panic!("expected Decode, got {err:?}");
    };
    assert_eq!(
        path,
        "data.viewUserStack.userStack.stackedClassList[0].pelotonClassId"
    );
}

#[tokio::test]
async fn scheduling_is_read_back_and_unscheduling_too() {
    let (_server, gateway, client) = setup().await;
    let start = at(24);

    let item = client.schedule_class(&token(1), start).await.unwrap();
    assert_eq!(item.scheduled_start_time, Some(start));
    assert_eq!(item.ride_id().as_ref(), Some(token(1).ride_id()));
    assert_eq!(item.is_scheduled, Some(true));

    // Only classes are listed, not other kinds of calendar entry.
    let listed = client.schedule(at(0), at(48)).await.unwrap();
    assert_eq!(listed, std::slice::from_ref(&item));

    client.unschedule(&item).await.unwrap();
    assert_eq!(client.schedule(at(0), at(48)).await.unwrap().len(), 0);
    assert_eq!(
        gateway.operations(),
        [
            "AddClassToSchedule",
            "UserScheduledItemsList",
            "UserScheduledItemsList",
            "RemoveClassFromSchedule",
            "UserScheduledItemsList",
            "UserScheduledItemsList"
        ]
    );
}

#[tokio::test]
async fn a_refused_schedule_is_an_error_not_a_success() {
    let (_server, gateway, client) = setup().await;
    gateway.refuse_scheduling.store(true, Ordering::SeqCst);

    let err = client
        .schedule_class(&token(1), at(24 * 30))
        .await
        .unwrap_err();
    let Error::Refused { kind } = &err else {
        panic!("expected Refused, got {err:?}");
    };
    assert_eq!(kind, "CannotScheduleClassError");
    // Nothing to read back after a refusal.
    assert_eq!(gateway.operations(), ["AddClassToSchedule"]);
}

#[tokio::test]
async fn unscheduling_an_entry_already_gone_is_refused() {
    let (_server, _gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();
    client.unschedule(&item).await.unwrap();

    let err = client.unschedule(&item).await.unwrap_err();
    let Error::Refused { kind } = &err else {
        panic!("expected Refused, got {err:?}");
    };
    assert_eq!(kind, "ScheduledClassDoesNotExistError");
}

#[tokio::test]
async fn schedule_writes_the_gateway_ignored_are_not_reflected() {
    let (_server, gateway, client) = setup().await;
    let kept = client.schedule_class(&token(1), at(24)).await.unwrap();
    gateway.ignore_writes.store(true, Ordering::SeqCst);

    let err = client.schedule_class(&token(2), at(30)).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
    let err = client.unschedule(&kept).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
}

#[tokio::test]
async fn graphql_raw_returns_the_whole_answer() {
    let (_server, gateway, client) = setup().await;
    gateway.errors.store(true, Ordering::SeqCst);

    let answer = client
        .graphql_raw(
            "query ViewUserStack { viewUserStack { numClasses } }",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(answer["errors"][0]["extensions"]["code"], "BAD_USER_INPUT");
}

#[tokio::test]
async fn removing_one_class_keeps_the_others_in_order() {
    let (_server, gateway, client) = setup().await;
    client
        .set_stack(&[token(1), token(2), token(3)])
        .await
        .unwrap();

    let stack = client.remove_from_stack(token(2).ride_id()).await.unwrap();
    assert_eq!(stack.ride_ids(), [token(1).ride_id(), token(3).ride_id()]);
    assert!(!stack.contains(token(2).ride_id()));

    let before = gateway.operations().len();
    let err = client
        .remove_from_stack(token(2).ride_id())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err:?}");
    // Only a read: nothing written for a class that is not there.
    assert_eq!(&gateway.operations()[before..], ["ViewUserStack"]);
}

#[tokio::test]
async fn stacked_classes_come_with_their_details() {
    let (server, _gateway, client) = setup().await;
    for n in [1, 2] {
        let id = token(n).ride_id().to_string();
        Mock::given(method("GET"))
            .and(path(format!("/api/ride/{id}/details")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ride": { "id": id, "title": format!("Synthetic class {n}") },
            })))
            .mount(&server)
            .await;
    }
    client.set_stack(&[token(2), token(1)]).await.unwrap();

    let rides = client.stacked_classes().await.unwrap();
    let titles: Vec<_> = rides.iter().map(|r| r.title.as_deref().unwrap()).collect();
    assert_eq!(titles, ["Synthetic class 2", "Synthetic class 1"]);
}

#[tokio::test]
async fn other_kinds_of_calendar_entry_are_listed_by_kind() {
    let (_server, _gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();

    let entries = client.schedule_entries(at(0), at(48)).await.unwrap();
    assert_eq!(
        entries,
        [
            spinstack::ScheduleEntry::Class(item),
            spinstack::ScheduleEntry::Other {
                kind: "ScheduledSession".to_owned()
            },
        ]
    );
}

#[tokio::test]
async fn a_scheduled_class_is_found_by_id_until_removed() {
    let (_server, gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();

    let before = gateway.operations().len();
    assert_eq!(
        client.scheduled_class(&item.id).await.unwrap().as_ref(),
        Some(&item)
    );
    // One lookup by id, not a scan of the calendar.
    assert_eq!(&gateway.operations()[before..], ["ScheduledClass"]);

    client.unschedule(&item).await.unwrap();
    assert_eq!(client.scheduled_class(&item.id).await.unwrap(), None);
}

#[tokio::test]
async fn a_rejected_document_is_a_graphql_error_not_a_bare_400() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "errors": [{
                "message": "Unknown argument \"zzzProbe\" on field \"Mutation.synthetic\".",
                "extensions": { "code": "GRAPHQL_VALIDATION_FAILED" },
            }],
        })))
        .mount(&server)
        .await;
    let client = client_with_gateway(&server).await;

    let err = client.stack().await.unwrap_err();
    let Error::GraphQl { codes } = &err else {
        panic!("expected GraphQl, got {err:?}");
    };
    assert_eq!(codes, &["GRAPHQL_VALIDATION_FAILED"]);
    // The raw call returns the whole answer, messages included.
    let answer = client
        .graphql_raw(
            "mutation { synthetic(zzzProbe: 1) { __typename } }",
            json!({}),
        )
        .await
        .unwrap();
    assert_eq!(
        answer["errors"][0]["extensions"]["code"],
        "GRAPHQL_VALIDATION_FAILED"
    );
}

#[tokio::test]
async fn a_400_from_the_rest_api_is_still_an_upstream_error() {
    let server = MockServer::start().await;
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "detail": "x" })))
        .mount(&server)
        .await;
    let client = client_with_gateway(&server).await;

    let err = client.me().await.unwrap_err();
    assert!(matches!(err, Error::Upstream { status: 400 }), "{err:?}");
}

#[tokio::test]
async fn rescheduling_moves_the_entry_and_is_read_back() {
    let (server, _gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();

    // Once: `at` counts from now, and two calls can fall in different seconds.
    let new_time = at(30);
    let moved = client.reschedule(&item, new_time).await.unwrap();

    assert_ne!(moved.id, item.id);
    assert_eq!(moved.scheduled_start_time, Some(new_time));
    assert_eq!(moved.ride_id().as_ref(), Some(token(1).ride_id()));
    assert_eq!(client.scheduled_class(&item.id).await.unwrap(), None);
    assert_eq!(
        client.scheduled_class(&moved.id).await.unwrap().as_ref(),
        Some(&moved)
    );
    // The entry's own id is what is sent, with the new time.
    let requests = server.received_requests().await.unwrap();
    let reschedule = requests
        .iter()
        .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap())
        .find(|body| body["operationName"] == "RescheduleClass")
        .unwrap();
    assert_eq!(reschedule["variables"]["input"]["id"], item.id.as_str());
    assert_eq!(
        reschedule["variables"]["input"]["scheduledStartTime"],
        new_time.to_string()
    );
}

#[tokio::test]
async fn a_refused_or_ignored_move_is_an_error() {
    let (_server, gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();

    gateway.refuse_scheduling.store(true, Ordering::SeqCst);
    let err = client.reschedule(&item, at(24 * 30)).await.unwrap_err();
    assert!(
        matches!(&err, Error::Refused { kind } if kind == "CannotScheduleClassError"),
        "{err:?}"
    );

    gateway.refuse_scheduling.store(false, Ordering::SeqCst);
    gateway.ignore_writes.store(true, Ordering::SeqCst);
    let err = client.reschedule(&item, at(30)).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
}

#[tokio::test]
async fn moving_an_entry_already_gone_is_refused() {
    let (_server, _gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();
    client.unschedule(&item).await.unwrap();

    let err = client.reschedule(&item, at(30)).await.unwrap_err();
    assert!(
        matches!(&err, Error::Refused { kind } if kind == "ScheduledClassDoesNotExistError"),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_move_that_leaves_the_old_entry_is_not_reflected() {
    let (_server, gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();
    gateway.keep_old_on_move.store(true, Ordering::SeqCst);

    let err = client.reschedule(&item, at(30)).await.unwrap_err();
    let Error::NotReflected { expected, .. } = &err else {
        panic!("expected NotReflected, got {err:?}");
    };
    assert!(expected.contains("old entry"), "{expected}");
}

#[tokio::test]
async fn an_ignored_move_answered_under_the_same_id_is_not_reflected() {
    let (_server, gateway, client) = setup().await;
    let item = client.schedule_class(&token(1), at(24)).await.unwrap();
    gateway.echo_move.store(true, Ordering::SeqCst);

    // Close enough that the old entry sits inside the read-back window.
    let half_hour_later = at(24).checked_add(SignedDuration::from_mins(30)).unwrap();
    let err = client.reschedule(&item, half_hour_later).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
}

#[tokio::test]
async fn an_entry_placed_at_another_time_is_not_reflected() {
    let (_server, gateway, client) = setup().await;
    gateway.misplace.store(true, Ordering::SeqCst);

    let err = client.schedule_class(&token(1), at(24)).await.unwrap_err();
    assert!(matches!(err, Error::NotReflected { .. }), "{err:?}");
}
