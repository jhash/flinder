use std::sync::Arc;

use flinder_core::DatePair;
use flinder_engine::testing::{FakeSource, calendar_row, flight, itinerary, pair};
use flinder_engine::{Config, Engine};
use flinder_mcp::FlinderServer;
use flinder_store::Store;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

const EXPECTED_TOOLS: [&str; 14] = [
    "delete_trip",
    "explore",
    "flexible_dates",
    "get_preferences",
    "get_trip",
    "insights",
    "list_trips",
    "multi_city",
    "price_history",
    "search_flights",
    "set_preferences",
    "set_trip_active",
    "track_trip",
    "update_trip",
];

async fn connect(source: FakeSource) -> RunningService<RoleClient, Client> {
    connect_with_store(source).await.0
}

async fn connect_with_store(source: FakeSource) -> (RunningService<RoleClient, Client>, Store) {
    connect_with_calendar(Arc::new(source), None).await
}

async fn connect_with_calendar(
    source: Arc<FakeSource>,
    calendar: Option<FakeSource>,
) -> (RunningService<RoleClient, Client>, Store) {
    let store = Store::open_memory().await.unwrap();
    let calendar = calendar.map(|c| Arc::new(c) as Arc<dyn flinder_core::FareSource>);
    let engine = Arc::new(Engine::new(
        store.clone(),
        source,
        calendar,
        Config::default(),
    ));
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let service = FlinderServer::new(engine).serve(server_io).await.unwrap();
        service.waiting().await.unwrap();
    });
    (Client.serve(client_io).await.unwrap(), store)
}

async fn call(
    client: &RunningService<RoleClient, Client>,
    name: &'static str,
    args: Value,
) -> CallToolResult {
    let params = CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone());
    client.call_tool(params).await.unwrap()
}

fn text(result: &CallToolResult) -> String {
    result.content[0].as_text().unwrap().text.clone()
}

fn json_of(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{}", text(result));
    serde_json::from_str(&text(result)).unwrap()
}

fn day(offset: u64) -> String {
    (chrono::Local::now().date_naive() + chrono::Days::new(offset)).to_string()
}

fn dates(depart: &str) -> DatePair {
    pair(depart, None)
}

#[tokio::test]
async fn lists_every_tool() {
    let client = connect(FakeSource::new()).await;
    let mut names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    names.sort();
    assert_eq!(names, EXPECTED_TOOLS);
}

#[tokio::test]
async fn server_info_carries_instructions() {
    let client = connect(FakeSource::new()).await;
    let info = client.peer_info().unwrap();
    let instructions = info.instructions.clone().unwrap();
    assert!(instructions.starts_with("Flight search and price tracking"));
}

#[tokio::test]
async fn track_trip_then_list_trips_shows_it() {
    let client = connect(FakeSource::new()).await;
    let tracked = call(
        &client,
        "track_trip",
        json!({"to": "lis", "depart": day(30), "nights": "5-7", "name": "Lisbon", "target_price": 400}),
    )
    .await;
    let id = json_of(&tracked)["id"].as_i64().unwrap();
    let listed = json_of(&call(&client, "list_trips", json!({})).await);
    let trips = listed.as_array().unwrap();
    assert_eq!(trips.len(), 1);
    assert_eq!(trips[0]["id"], id);
    assert_eq!(trips[0]["name"], "Lisbon");
    assert_eq!(trips[0]["destination"], "LIS");
    assert_eq!(trips[0]["origin"], "");
    assert_eq!(trips[0]["target_price"], 400);
    assert!(trips[0]["latest_best"].is_null());
}

#[tokio::test]
async fn search_flights_returns_ranked_rows_and_url() {
    let source = FakeSource::new().with_itineraries(
        "SFO",
        "LIS",
        dates(&day(30)),
        vec![itinerary("SFO", "LIS", 500), itinerary("SFO", "LIS", 300)],
    );
    let client = connect(source).await;
    let result = call(
        &client,
        "search_flights",
        json!({"to": "LIS", "from": "SFO", "depart": day(30), "limit": 1}),
    )
    .await;
    let body = json_of(&result);
    let rows = body["results"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["best"], true);
    assert_eq!(rows[0]["price"], 300);
    assert!(rows[0]["cost"]["effective"].is_i64());
    assert!(rows[0]["return"].is_null());
    let link = rows[0]["booking_url"].as_str().unwrap();
    assert!(link.starts_with(BOOKING_PAGE), "{link}");
    assert_eq!(body["google_url"], "https://fake.test/SFO-LIS");
}

const BOOKING_PAGE: &str = "https://www.google.com/travel/flights/booking?tfs=";

#[tokio::test]
async fn search_flights_returns_both_legs_with_the_best_first() {
    let dates = pair(&day(30), Some(&day(37)));
    let back = |number: &str, price: i64| {
        flinder_engine::testing::flight(
            "LIS",
            "SFO",
            number,
            &format!("{} 09:00", day(37)),
            &format!("{} 17:00", day(37)),
            price,
        )
    };
    let source = FakeSource::new()
        .with_itineraries("SFO", "LIS", dates, vec![itinerary("SFO", "LIS", 500)])
        .with_returns(
            "SFO",
            "LIS",
            dates,
            "XX100",
            vec![back("XX7", 650), back("XX8", 600)],
        );
    let client = connect(source).await;
    let result = call(
        &client,
        "search_flights",
        json!({"to": "LIS", "from": "SFO", "depart": day(30), "return": day(37)}),
    )
    .await;
    let body = json_of(&result);
    let rows = body["results"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["best"], true);
    assert_eq!(rows[1]["best"], false);
    assert_eq!(rows[0]["price"], 600);
    assert_eq!(rows[0]["outbound"]["segments"][0]["flight_number"], "XX100");
    assert_eq!(rows[0]["return"]["segments"][0]["flight_number"], "XX8");
    assert_eq!(rows[0]["complete"], true);
    assert!(rows[0]["reason"].is_string());
    let link = rows[0]["booking_url"].as_str().unwrap();
    assert!(link.starts_with(BOOKING_PAGE), "{link}");
}

#[tokio::test]
async fn flexible_dates_sorts_pairs_by_effective_cost() {
    let source = FakeSource::new()
        .with_itineraries(
            "SFO",
            "LIS",
            dates(&day(30)),
            vec![itinerary("SFO", "LIS", 700)],
        )
        .with_itineraries(
            "SFO",
            "LIS",
            dates(&day(31)),
            vec![itinerary("SFO", "LIS", 400)],
        );
    let client = connect(source).await;
    let result = call(
        &client,
        "flexible_dates",
        json!({"to": "LIS", "from": "SFO", "depart": format!("{}..{}", day(30), day(31))}),
    )
    .await;
    let body = json_of(&result);
    let pairs = body["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0]["dates"]["depart"], day(31));
    assert_eq!(pairs[0]["cheapest"], 400);
    assert_eq!(pairs[0]["best"], true);
    assert_eq!(pairs[1]["best"], false);
    for pair in pairs {
        let link = pair["booking_url"].as_str().unwrap();
        assert!(link.starts_with(BOOKING_PAGE), "{link}");
    }
    assert_eq!(body["best"]["dates"]["depart"], day(31));
    assert_eq!(body["best"]["best"], true);
    assert!(body["best"]["booking_url"].is_string());
}

#[tokio::test]
async fn flexible_dates_include_the_cached_cheapest_days() {
    let mut stopping = calendar_row("NYC", "LIS", &day(40), None, 222);
    stopping.transfers = 1;
    let calendar = FakeSource::new().with_month_matrix(vec![stopping]);
    let (client, _) = connect_with_calendar(Arc::new(FakeSource::new()), Some(calendar)).await;
    let result = call(
        &client,
        "flexible_dates",
        json!({"to": "LIS", "depart": day(40)}),
    )
    .await;
    let body = json_of(&result);
    let days = body["cheapest_days"].as_array().unwrap();
    assert_eq!(days.len(), 1);
    assert_eq!(days[0]["date"], day(40));
    assert_eq!(days[0]["price"], 222);
    assert_eq!(days[0]["stops"], 1);
    assert_eq!(days[0]["in_window"], true);
}

#[tokio::test]
async fn flexible_dates_report_unavailable_cheapest_days() {
    let calendar = FakeSource::new().with_calendar_failure("503 unavailable");
    let (client, _) = connect_with_calendar(Arc::new(FakeSource::new()), Some(calendar)).await;
    let result = call(
        &client,
        "flexible_dates",
        json!({"to": "LIS", "depart": day(40)}),
    )
    .await;
    let body = json_of(&result);
    assert!(body["cheapest_days"].as_array().unwrap().is_empty());
    let error = body["cheapest_days_error"].as_str().unwrap();
    assert!(error.contains("503 unavailable"), "{error}");
}

#[tokio::test]
async fn bad_spec_is_a_tool_error_not_a_protocol_error() {
    let client = connect(FakeSource::new()).await;
    let result = call(
        &client,
        "search_flights",
        json!({"to": "LIS", "depart": "tomorrow"}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("invalid date"));
}

#[tokio::test]
async fn return_and_nights_together_is_a_tool_error() {
    let client = connect(FakeSource::new()).await;
    let result = call(
        &client,
        "search_flights",
        json!({"to": "LIS", "depart": day(30), "return": day(37), "nights": "7"}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
}

#[tokio::test]
async fn oversized_date_specs_are_tool_errors() {
    let client = connect(FakeSource::new()).await;
    let decade = format!("{}..{}", day(1), day(3650));
    let cases = [
        ("search_flights", json!({"to": "LIS", "depart": decade})),
        ("flexible_dates", json!({"to": "LIS", "depart": decade})),
        ("track_trip", json!({"to": "LIS", "depart": decade})),
        ("explore", json!({"depart": decade})),
        (
            "track_trip",
            json!({"to": "LIS", "depart": day(30), "nights": "1-500"}),
        ),
        (
            "search_flights",
            json!({"to": "LIS", "depart": format!("{}~400", day(30))}),
        ),
    ];
    for (tool, args) in cases {
        let result = call(&client, tool, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{tool} {args}");
    }
    let listed = json_of(&call(&client, "list_trips", json!({})).await);
    assert!(listed.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn unknown_trip_id_is_a_tool_error() {
    let client = connect(FakeSource::new()).await;
    for tool in ["price_history", "insights"] {
        let result = call(&client, tool, json!({"trip_id": 99})).await;
        assert_eq!(result.is_error, Some(true), "{tool}");
        assert!(text(&result).contains("no trip with id 99"), "{tool}");
    }
}

#[tokio::test]
async fn history_tools_work_on_a_trip_without_observations() {
    let client = connect(FakeSource::new()).await;
    let tracked = call(
        &client,
        "track_trip",
        json!({"to": "LIS", "depart": day(30)}),
    )
    .await;
    let id = json_of(&tracked)["id"].as_i64().unwrap();
    let history = json_of(&call(&client, "price_history", json!({"trip_id": id})).await);
    assert_eq!(history["series"], json!([]));
    let insights = json_of(&call(&client, "insights", json!({"trip_id": id})).await);
    assert!(insights["best_depart_weekday"].is_null());
    assert_eq!(insights["lead_time"], json!([]));
}

#[tokio::test]
async fn preferences_round_trip_and_validate() {
    let client = connect(FakeSource::new()).await;
    let mut prefs = json_of(&call(&client, "get_preferences", json!({})).await);
    prefs["stop_penalty"] = json!(123);
    let saved = call(&client, "set_preferences", json!({"preferences": prefs})).await;
    assert_eq!(json_of(&saved)["stop_penalty"], 123);
    let reread = json_of(&call(&client, "get_preferences", json!({})).await);
    assert_eq!(reread["stop_penalty"], 123);

    let bad = call(
        &client,
        "set_preferences",
        json!({"preferences": {"stop_penalty": "lots"}}),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    let unchanged = json_of(&call(&client, "get_preferences", json!({})).await);
    assert_eq!(unchanged["stop_penalty"], 123);
}

#[tokio::test]
async fn set_preferences_normalises_and_rejects_unusable_homes() {
    let client = connect(FakeSource::new()).await;
    let mut prefs = json_of(&call(&client, "get_preferences", json!({})).await);
    prefs["home"]["airports"][0]["code"] = json!("bos");
    prefs["currency"] = json!("eur");
    let saved = json_of(&call(&client, "set_preferences", json!({"preferences": prefs})).await);
    assert_eq!(saved["home"]["airports"][0]["code"], "BOS");
    assert_eq!(saved["currency"], "EUR");

    let mut homeless = saved.clone();
    homeless["home"]["airports"] = json!([]);
    let result = call(&client, "set_preferences", json!({"preferences": homeless})).await;
    assert_eq!(result.is_error, Some(true));
    let mut bad_currency = saved.clone();
    bad_currency["currency"] = json!("dollars");
    let result = call(
        &client,
        "set_preferences",
        json!({"preferences": bad_currency}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let unchanged = json_of(&call(&client, "get_preferences", json!({})).await);
    assert_eq!(unchanged, saved);
}

#[tokio::test]
async fn explore_without_travelpayouts_or_a_shortlist_is_a_tool_error() {
    let client = connect(FakeSource::new()).await;
    let result = call(&client, "explore", json!({"depart": day(30)})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("travelpayouts_token"),
        "{}",
        text(&result)
    );
}

#[tokio::test]
async fn explore_without_travelpayouts_checks_the_shortlist_live() {
    let client = connect(FakeSource::new()).await;
    let result = call(
        &client,
        "explore",
        json!({"depart": day(30), "destinations": ["lis"]}),
    )
    .await;
    assert!(json_of(&result).as_array().unwrap().is_empty());
}

#[tokio::test]
async fn explore_shortlist_checks_uncached_destinations_live() {
    let depart = day(40);
    let calendar =
        FakeSource::new().with_calendar(vec![calendar_row("JFK", "MIA", &depart, None, 120)]);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "SJU",
        dates(&depart),
        vec![itinerary("JFK", "SJU", 310)],
    ));
    let (client, _) = connect_with_calendar(google, Some(calendar)).await;
    let result = call(
        &client,
        "explore",
        json!({"depart": depart, "destinations": ["sju", "mia", "cun"]}),
    )
    .await;
    let hits = json_of(&result);
    let mut found: Vec<&str> = hits
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["destination"].as_str().unwrap())
        .collect();
    found.sort();
    assert_eq!(found, vec!["MIA", "SJU"]);
    let sju = hits
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["destination"] == "SJU")
        .unwrap();
    assert!(sju["cached_price"].is_null());
    assert_eq!(sju["cache"], "not_cached");
}

#[tokio::test]
async fn explore_verifies_for_the_requested_adults() {
    let depart = day(40);
    let calendar =
        FakeSource::new().with_calendar(vec![calendar_row("JFK", "MIA", &depart, None, 120)]);
    let google = Arc::new(FakeSource::new());
    let (client, _) = connect_with_calendar(google.clone(), Some(calendar)).await;
    let result = call(&client, "explore", json!({"depart": depart, "adults": 2})).await;
    let hits = json_of(&result);
    assert_eq!(hits[0]["destination"], "MIA");
    let calls = google.search_calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|q| q.passengers.adults == 2));
}

#[tokio::test]
async fn observations_feed_list_trips_and_history() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let tracked = call(
        &client,
        "track_trip",
        json!({"to": "LIS", "from": "SFO", "depart": day(30)}),
    )
    .await;
    let id = json_of(&tracked)["id"].as_i64().unwrap();
    let run_id = store
        .start_run(chrono::Utc::now().date_naive(), flinder_store::Slot::Manual)
        .await
        .unwrap();
    store
        .record_observation(&observation(id, run_id, 450))
        .await
        .unwrap();
    let listed = json_of(&call(&client, "list_trips", json!({})).await);
    assert_eq!(listed[0]["latest_best"]["price"], 450);
    let history = json_of(&call(&client, "price_history", json!({"trip_id": id})).await);
    assert_eq!(history["series"].as_array().unwrap().len(), 1);
    assert_eq!(history["series"][0]["price"], 450);
    let insights = json_of(&call(&client, "insights", json!({"trip_id": id})).await);
    assert!(insights["current_level"].is_null());
}

fn observation(trip_id: i64, run_id: i64, price: i64) -> flinder_store::Observation {
    let ranked = flinder_core::rank(
        vec![itinerary("SFO", "LIS", price)],
        &flinder_core::Preferences::default(),
    )
    .remove(0);
    flinder_store::Observation {
        trip_id,
        run_id,
        observed_at: chrono::Utc::now(),
        dates: dates(&day(30)),
        cheapest_price: Some(price),
        best: Some(ranked),
        typical_low: None,
        typical_high: None,
        source: "fake".into(),
        error: None,
    }
}

fn at(offset: u64, clock: &str) -> String {
    format!("{} {clock}", day(offset))
}

fn holiday_source() -> FakeSource {
    let leg = |from: &str, to: &str, number: &str, offset: u64, price: i64| {
        flight(
            from,
            to,
            number,
            &at(offset, "09:00"),
            &at(offset, "13:00"),
            price,
        )
    };
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            dates(&day(60)),
            vec![leg("JFK", "LAX", "DL1", 60, 250)],
        )
        .with_itineraries(
            "LAX",
            "HNL",
            dates(&day(63)),
            vec![
                leg("LAX", "HNL", "HA2", 63, 150),
                leg("LAX", "HNL", "DL4", 63, 300),
            ],
        )
        .with_itineraries(
            "HNL",
            "JFK",
            dates(&day(73)),
            vec![leg("HNL", "JFK", "DL3", 73, 400)],
        )
}

fn starts_with_booking_page(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|url| url.starts_with(BOOKING_PAGE))
}

#[tokio::test]
async fn multi_city_returns_one_ticket_and_separate_ticket_links() {
    let client = connect(holiday_source()).await;
    let result = call(
        &client,
        "multi_city",
        json!({
            "legs": [
                {"from": "JFK", "to": "LAX", "depart": day(60)},
                {"from": "LAX", "to": "HNL"},
                {"from": "HNL", "to": "JFK"}
            ],
            "stays": [{"at": "LAX", "nights": "3"}, {"at": "hnl", "nights": "10"}],
            "adults": 2
        }),
    )
    .await;
    let body = json_of(&result);

    let separate = &body["separate_tickets"][0];
    assert_eq!(separate["best"], true);
    assert_eq!(separate["dates"], json!([day(60), day(63), day(73)]));
    assert_eq!(separate["price"], 800);
    assert_eq!(separate["per_person"], 400);
    assert_eq!(body["prices"], "total for 2 adults");
    let links = separate["booking_urls"].as_array().unwrap();
    assert_eq!(links.len(), 3);
    assert!(links.iter().all(starts_with_booking_page));
    assert!(
        separate["warning"]
            .as_str()
            .unwrap()
            .contains("no protection if a leg is delayed")
    );
    assert!(
        separate["one_ticket_search_url"]
            .as_str()
            .unwrap()
            .contains("/travel/flights?tfs=")
    );

    let one = &body["one_ticket"][0];
    assert_eq!(one["best"], true);
    assert_eq!(one["airline"], "DL");
    assert_eq!(one["legs"].as_array().unwrap().len(), 3);
    assert!(starts_with_booking_page(&one["booking_url"]));
    assert!(one["price"].is_null());
    assert_eq!(one["separate_tickets_price"], 950);

    assert_eq!(body["requests"], 6);
    assert_eq!(body["requests_uncapped"], 6);
    assert_eq!(body["google_url"], one["search_url"]);
}

fn holiday_legs(times: [Value; 3]) -> Value {
    let [first, second, third] = times;
    json!({
        "legs": [
            {"from": "JFK", "to": "LAX", "depart": day(60), "times": first},
            {"from": "LAX", "to": "HNL", "times": second},
            {"from": "HNL", "to": "JFK", "times": third}
        ],
        "stays": [{"at": "LAX", "nights": "3"}, {"at": "HNL", "nights": "10"}]
    })
}

#[tokio::test]
async fn multi_city_leg_times_filter_warn_and_reach_the_google_link() {
    let client = connect(holiday_source()).await;
    let open = json_of(
        &call(
            &client,
            "multi_city",
            holiday_legs([json!({}), json!({}), json!({})]),
        )
        .await,
    );
    let timed = json_of(
        &call(
            &client,
            "multi_city",
            holiday_legs([
                json!({"depart": "08:00-10:00"}),
                json!({"depart": "-08:00"}),
                json!({"arrive": "-22:00"}),
            ]),
        )
        .await,
    );

    assert_eq!(open["warnings"], json!([]));
    assert_eq!(
        timed["warnings"],
        json!(["Leg 2: No flights match your times; showing the closest"])
    );
    assert!(
        timed["google_url"]
            .as_str()
            .unwrap()
            .contains("/travel/flights?tfs=")
    );
    assert_ne!(timed["google_url"], open["google_url"]);
    let overnight = call(
        &client,
        "multi_city",
        holiday_legs([json!({"depart": "22:00-06:00"}), json!({}), json!({})]),
    )
    .await;
    assert_eq!(overnight.is_error, Some(true));
}

#[tokio::test]
async fn multi_city_defaults_from_to_home_and_one_adult() {
    let client = connect(FakeSource::new()).await;
    let result = call(
        &client,
        "multi_city",
        json!({"legs": [{"to": "LAX", "depart": day(60)}, {"from": "LAX", "to": "home", "depart": day(65)}]}),
    )
    .await;
    let body = json_of(&result);
    assert_eq!(body["requests"], 6);
    assert!(body["separate_tickets"].as_array().unwrap().is_empty());
    assert!(body["one_ticket"].as_array().unwrap().is_empty());
    assert!(!body["errors"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn multi_city_rejects_bad_legs_and_unknown_stays_as_tool_errors() {
    let client = connect(FakeSource::new()).await;
    let one_leg = call(
        &client,
        "multi_city",
        json!({"legs": [{"to": "LAX", "depart": day(60)}]}),
    )
    .await;
    assert_eq!(one_leg.is_error, Some(true));
    let stray_stay = call(
        &client,
        "multi_city",
        json!({
            "legs": [{"to": "LAX", "depart": day(60)}, {"from": "LAX", "to": "home"}],
            "stays": [{"at": "SFO", "nights": "2"}]
        }),
    )
    .await;
    assert_eq!(stray_stay.is_error, Some(true));
    assert!(text(&stray_stay).contains("SFO"), "{}", text(&stray_stay));
}

async fn connect_shared(source: Arc<FakeSource>) -> (RunningService<RoleClient, Client>, Store) {
    let store = Store::open_memory().await.unwrap();
    let engine = Arc::new(Engine::new(store.clone(), source, None, Config::default()));
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let service = FlinderServer::new(engine).serve(server_io).await.unwrap();
        service.waiting().await.unwrap();
    });
    (Client.serve(client_io).await.unwrap(), store)
}

fn family() -> flinder_core::Passengers {
    flinder_core::Passengers {
        children: 1,
        ..flinder_core::Passengers::adults(2)
    }
}

#[tokio::test]
async fn search_tools_search_for_the_requested_party_and_label_prices() {
    let source = Arc::new(FakeSource::new().with_itineraries(
        "SFO",
        "LIS",
        dates(&day(30)),
        vec![itinerary("SFO", "LIS", 900)],
    ));
    let (client, _) = connect_shared(source.clone()).await;
    let args = json!({"to": "LIS", "from": "SFO", "depart": day(30), "adults": 2, "children": 1});

    let searched = json_of(&call(&client, "search_flights", args.clone()).await);
    let flexible = json_of(&call(&client, "flexible_dates", args).await);

    assert!(
        source
            .search_calls()
            .iter()
            .all(|q| q.passengers == family())
    );
    assert_eq!(searched["passengers"]["adults"], 2);
    assert_eq!(searched["passengers"]["children"], 1);
    assert_eq!(searched["prices"], "total for 2 adults, 1 child");
    assert_eq!(searched["results"][0]["price"], 900);
    assert_eq!(searched["results"][0]["per_person"], 300);
    assert_eq!(flexible["prices"], "total for 2 adults, 1 child");
}

#[tokio::test]
async fn passengers_default_to_preferences_and_are_tracked() {
    let source = Arc::new(FakeSource::new());
    let (client, store) = connect_shared(source.clone()).await;
    let mut prefs = store.load_prefs().await.unwrap();
    prefs.default_adults = 2;
    store.save_prefs(&prefs).await.unwrap();

    call(
        &client,
        "search_flights",
        json!({"to": "LIS", "from": "SFO", "depart": day(30)}),
    )
    .await;
    call(
        &client,
        "track_trip",
        json!({"to": "LIS", "depart": day(30), "children": 1}),
    )
    .await;
    let solo = call(
        &client,
        "track_trip",
        json!({"to": "LIS", "depart": day(30), "adults": 0}),
    )
    .await;

    assert!(
        source
            .search_calls()
            .iter()
            .all(|q| q.passengers == flinder_core::Passengers::adults(2))
    );
    assert_eq!(solo.is_error, Some(true));
    let listed = json_of(&call(&client, "list_trips", json!({})).await);
    let trips = listed.as_array().unwrap();
    assert_eq!(trips.len(), 1);
    assert_eq!(trips[0]["passengers"]["adults"], 2);
    assert_eq!(trips[0]["passengers"]["children"], 1);
}

#[tokio::test]
async fn multi_city_limits_airports_and_stays() {
    let client = connect(FakeSource::new()).await;
    let crowded = call(
        &client,
        "multi_city",
        json!({"legs": [{"from": "JFK,LGA,EWR,HPN", "to": "LAX", "depart": day(60)}, {"from": "LAX", "to": "home", "depart": day(65)}]}),
    )
    .await;
    assert_eq!(crowded.is_error, Some(true));
    assert!(text(&crowded).contains("at most 3"), "{}", text(&crowded));
    let stays: Vec<Value> = (0..7)
        .map(|_| json!({"at": "LAX", "nights": "2"}))
        .collect();
    let many_stays = call(
        &client,
        "multi_city",
        json!({"legs": [{"to": "LAX", "depart": day(60)}, {"from": "LAX", "to": "home"}], "stays": stays}),
    )
    .await;
    assert_eq!(many_stays.is_error, Some(true));
    assert!(text(&many_stays).contains("stays"), "{}", text(&many_stays));
}

#[tokio::test]
async fn search_flights_keeps_returns_inside_the_requested_times() {
    let dates = pair(&day(30), Some(&day(37)));
    let back = |number: &str, depart: &str, price: i64| {
        flight(
            "LIS",
            "SFO",
            number,
            &format!("{} {depart}", day(37)),
            &format!("{} 23:00", day(37)),
            price,
        )
    };
    let source = FakeSource::new()
        .with_itineraries("SFO", "LIS", dates, vec![itinerary("SFO", "LIS", 500)])
        .with_returns(
            "SFO",
            "LIS",
            dates,
            "XX100",
            vec![back("XX7", "08:00", 600), back("XX8", "13:00", 650)],
        );
    let client = connect(source).await;
    let result = call(
        &client,
        "search_flights",
        json!({
            "to": "LIS",
            "from": "SFO",
            "depart": day(30),
            "return": day(37),
            "times": {"ret": {"depart": "12:00-"}},
        }),
    )
    .await;
    let body = json_of(&result);
    let rows = body["results"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["return"]["segments"][0]["flight_number"], "XX8");
}

#[tokio::test]
async fn bad_times_and_min_nights_are_tool_errors() {
    let client = connect(FakeSource::new()).await;
    let bad_time = call(
        &client,
        "search_flights",
        json!({"to": "LIS", "depart": day(30), "times": {"outbound": {"depart": "25:00-"}}}),
    )
    .await;
    assert_eq!(bad_time.is_error, Some(true));
    assert!(text(&bad_time).contains("HH:MM"), "{}", text(&bad_time));
    let overnight = call(
        &client,
        "flexible_dates",
        json!({"to": "LIS", "depart": day(30), "times": {"outbound": {"arrive": "22:00-06:00"}}}),
    )
    .await;
    assert_eq!(overnight.is_error, Some(true));
    let one_way = call(
        &client,
        "track_trip",
        json!({"to": "LIS", "depart": day(30), "min_nights": 3}),
    )
    .await;
    assert_eq!(one_way.is_error, Some(true));
    assert!(text(&one_way).contains("min nights needs a return"));
}

#[tokio::test]
async fn track_trip_stores_times_and_min_nights() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let tracked = call(
        &client,
        "track_trip",
        json!({
            "to": "LIS",
            "depart": day(30),
            "return": format!("{}..{}", day(33), day(40)),
            "min_nights": 5,
            "times": {"outbound": {"depart": "12:00-", "arrive": ""}},
        }),
    )
    .await;
    let id = json_of(&tracked)["id"].as_i64().unwrap();
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.dates.min_nights, Some(5));
    assert_eq!(trip.times.outbound.depart.text(), "12:00-");
    assert!(trip.times.ret.is_empty());
}

async fn track(client: &RunningService<RoleClient, Client>, args: Value) -> i64 {
    json_of(&call(client, "track_trip", args).await)["id"]
        .as_i64()
        .unwrap()
}

async fn track_with_history(
    client: &RunningService<RoleClient, Client>,
    store: &Store,
    args: Value,
) -> i64 {
    let id = track(client, args).await;
    let run_id = store
        .start_run(chrono::Utc::now().date_naive(), flinder_store::Slot::Manual)
        .await
        .unwrap();
    store
        .record_observation(&observation(id, run_id, 450))
        .await
        .unwrap();
    id
}

async fn listed_ids(client: &RunningService<RoleClient, Client>) -> Vec<i64> {
    json_of(&call(client, "list_trips", json!({})).await)
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_i64().unwrap())
        .collect()
}

fn statuses(body: &Value) -> Vec<(i64, String)> {
    body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["trip_id"].as_i64().unwrap(),
                r["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn status(id: i64, text: &str) -> (i64, String) {
    (id, text.to_string())
}

#[tokio::test]
async fn track_trip_returns_the_full_record() {
    let client = connect(FakeSource::new()).await;
    let body = json_of(
        &call(
            &client,
            "track_trip",
            json!({"to": "lis", "from": "jfk", "depart": day(30), "nights": "5-7", "adults": 2, "cabin": "business", "target_price": 900}),
        )
        .await,
    );
    assert!(body["id"].is_i64());
    assert_eq!(body["name"], "JFK to LIS");
    assert_eq!(body["origin"], "JFK");
    assert_eq!(body["passengers"]["adults"], 2);
    assert_eq!(body["cabin"], "business");
    assert_eq!(body["target_price"], 900);
    assert_eq!(body["dates"]["ret"]["kind"], "length");
    assert_eq!(body["active"], true);
    assert!(body["created_at"].is_string());
    assert!(body["times"].is_object());
}

#[tokio::test]
async fn get_trip_returns_config_and_latest_best() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let id = track_with_history(
        &client,
        &store,
        json!({"to": "LIS", "from": "SFO", "depart": day(30)}),
    )
    .await;
    let body = json_of(&call(&client, "get_trip", json!({"trip_id": id})).await);
    assert_eq!(body["id"], id);
    assert_eq!(body["destination"], "LIS");
    assert_eq!(body["latest_best"]["price"], 450);
    assert_eq!(body["alert_below_typical"], true);

    let missing = call(&client, "get_trip", json!({"trip_id": id + 100})).await;
    assert_eq!(missing.is_error, Some(true));
    assert!(text(&missing).contains(&format!("no trip with id {}", id + 100)));
}

#[tokio::test]
async fn update_trip_changes_only_the_fields_passed() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let id = track_with_history(
        &client,
        &store,
        json!({"to": "LIS", "from": "SFO", "depart": day(30), "adults": 2, "target_price": 800, "name": "Lisbon"}),
    )
    .await;
    let renamed = json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "name": "Lisbon solo", "target_price": null}),
        )
        .await,
    );
    assert_eq!(renamed["changed"], json!(["name", "target_price"]));
    assert_eq!(renamed["history_reset"], false);
    assert_eq!(renamed["trip"]["name"], "Lisbon solo");
    assert!(renamed["trip"]["target_price"].is_null());
    assert_eq!(renamed["trip"]["passengers"]["adults"], 2);
    assert_eq!(renamed["trip"]["latest_best"]["price"], 450);
    assert_eq!(store.observations(id).await.unwrap().len(), 1);

    let solo = json_of(&call(&client, "update_trip", json!({"trip_id": id, "adults": 1})).await);
    assert_eq!(solo["changed"], json!(["passengers"]));
    assert_eq!(solo["history_reset"], true);
    assert_eq!(solo["trip"]["passengers"]["adults"], 1);
    assert!(solo["trip"]["latest_best"].is_null());
    assert!(store.observations(id).await.unwrap().is_empty());
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.origin, "SFO");
    assert_eq!(trip.name, "Lisbon solo");
    assert_eq!(listed_ids(&client).await, vec![id]);
}

#[tokio::test]
async fn update_trip_sets_and_clears_the_stop_limit_and_resets_history() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let id = track_with_history(
        &client,
        &store,
        json!({"to": "LIS", "from": "SFO", "depart": day(30), "name": "Lisbon"}),
    )
    .await;
    let tracked = json_of(&call(&client, "get_trip", json!({"trip_id": id})).await);
    assert!(tracked["max_stops"].is_null());

    let limited = json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "max_stops": 1}),
        )
        .await,
    );
    assert_eq!(limited["changed"], json!(["max_stops"]));
    assert_eq!(limited["history_reset"], true);
    assert_eq!(limited["trip"]["max_stops"], 1);
    assert!(store.observations(id).await.unwrap().is_empty());

    let renamed = json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "name": "Lisbon again"}),
        )
        .await,
    );
    assert_eq!(renamed["trip"]["max_stops"], 1);
    assert_eq!(renamed["history_reset"], false);

    let cleared = json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "max_stops": null}),
        )
        .await,
    );
    assert_eq!(cleared["changed"], json!(["max_stops"]));
    assert_eq!(cleared["history_reset"], true);
    assert!(cleared["trip"]["max_stops"].is_null());
    assert_eq!(store.get_trip(id).await.unwrap().unwrap().max_stops, None);

    let too_many = call(
        &client,
        "update_trip",
        json!({"trip_id": id, "max_stops": 3}),
    )
    .await;
    assert_eq!(too_many.is_error, Some(true));
    assert!(text(&too_many).contains("max_stops must be 0, 1 or 2"));
}

#[tokio::test]
async fn track_trip_and_list_trips_carry_the_stop_limit() {
    let client = connect(FakeSource::new()).await;
    let tracked = json_of(
        &call(
            &client,
            "track_trip",
            json!({"to": "BUR", "depart": day(30), "max_stops": 1}),
        )
        .await,
    );
    assert_eq!(tracked["max_stops"], 1);
    let listed = json_of(&call(&client, "list_trips", json!({})).await);
    assert_eq!(listed[0]["max_stops"], 1);
    let rejected = call(
        &client,
        "track_trip",
        json!({"to": "BUR", "depart": day(30), "max_stops": 5}),
    )
    .await;
    assert_eq!(rejected.is_error, Some(true));
}

#[tokio::test]
async fn search_flights_passes_its_stop_limit_to_google() {
    let when = day(30);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        dates(&when),
        vec![itinerary("JFK", "LAX", 300)],
    ));
    let (client, _store) = connect_with_calendar(google.clone(), None).await;
    let body = json_of(
        &call(
            &client,
            "search_flights",
            json!({"to": "LAX", "from": "JFK", "depart": when, "max_stops": 0}),
        )
        .await,
    );
    assert_eq!(body["results"].as_array().unwrap().len(), 1);
    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(0)]);
}

#[tokio::test]
async fn update_trip_merges_dates() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let id = track(
        &client,
        json!({"to": "LIS", "depart": day(30), "return": day(40), "min_nights": 5}),
    )
    .await;
    let exact = |offset: u64| flinder_core::DateSpec::Exact(day(offset).parse().unwrap());
    let moved = json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "depart": day(31)}),
        )
        .await,
    );
    assert_eq!(moved["changed"], json!(["dates"]));
    assert_eq!(moved["history_reset"], true);
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.dates.depart, exact(31));
    assert_eq!(
        trip.dates.ret,
        Some(flinder_core::ReturnSpec::Dates(exact(40)))
    );
    assert_eq!(trip.dates.min_nights, Some(5));

    json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "nights": "10"}),
        )
        .await,
    );
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(
        trip.dates.ret,
        Some(flinder_core::ReturnSpec::Length {
            min_nights: 10,
            max_nights: 10
        })
    );

    json_of(
        &call(
            &client,
            "update_trip",
            json!({"trip_id": id, "one_way": true}),
        )
        .await,
    );
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.dates.ret, None);
    assert_eq!(trip.dates.min_nights, None);
    assert_eq!(trip.dates.depart, exact(31));
}

#[tokio::test]
async fn update_trip_rejects_unknown_ids_empty_and_invalid_changes() {
    let client = connect(FakeSource::new()).await;
    let id = track(
        &client,
        json!({"to": "LIS", "depart": day(30), "adults": 2}),
    )
    .await;
    let cases = [
        (json!({"trip_id": id + 100, "adults": 1}), "no trip with id"),
        (json!({"trip_id": id}), "nothing to update"),
        (json!({"trip_id": id, "adults": 0}), "adults must be"),
        (
            json!({"trip_id": id, "return": day(40), "nights": "5"}),
            "either return or nights",
        ),
        (
            json!({"trip_id": id, "one_way": true, "nights": "5"}),
            "one_way cannot be combined",
        ),
    ];
    for (args, message) in cases {
        let result = call(&client, "update_trip", args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{args}");
        assert!(text(&result).contains(message), "{args}: {}", text(&result));
    }
    let body = json_of(&call(&client, "get_trip", json!({"trip_id": id})).await);
    assert_eq!(body["passengers"]["adults"], 2);
}

#[tokio::test]
async fn set_trip_active_pauses_and_resumes_with_a_result_per_id() {
    let client = connect(FakeSource::new()).await;
    let a = track(&client, json!({"to": "LIS", "depart": day(30)})).await;
    let b = track(&client, json!({"to": "OPO", "depart": day(30)})).await;
    let paused = json_of(
        &call(
            &client,
            "set_trip_active",
            json!({"trip_ids": [a, 999, b, a], "active": false}),
        )
        .await,
    );
    assert_eq!(
        statuses(&paused),
        vec![
            status(a, "updated"),
            status(999, "not_found"),
            status(b, "updated")
        ]
    );
    assert_eq!(paused["succeeded"], 2);
    assert_eq!(paused["failed"], 1);
    let missing = paused["results"][1]["error"].as_str().unwrap();
    assert!(missing.contains("no trip with id 999"));
    let trip = json_of(&call(&client, "get_trip", json!({"trip_id": a})).await);
    assert_eq!(trip["active"], false);

    let resumed = json_of(
        &call(
            &client,
            "set_trip_active",
            json!({"trip_id": a, "active": true}),
        )
        .await,
    );
    assert_eq!(statuses(&resumed), vec![status(a, "updated")]);
    let trip = json_of(&call(&client, "get_trip", json!({"trip_id": a})).await);
    assert_eq!(trip["active"], true);

    let unknown = call(
        &client,
        "set_trip_active",
        json!({"trip_ids": [998, 999], "active": false}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(text(&unknown).contains("not_found"));
    let none = call(&client, "set_trip_active", json!({"active": false})).await;
    assert_eq!(none.is_error, Some(true));
    assert!(text(&none).contains("pass trip_id or trip_ids"));
}

#[tokio::test]
async fn delete_trip_removes_trips_and_history_with_a_result_per_id() {
    let (client, store) = connect_with_store(FakeSource::new()).await;
    let route = json!({"to": "LIS", "from": "SFO", "depart": day(30)});
    let keep = track_with_history(&client, &store, route.clone()).await;
    let mut duplicate = route.clone();
    duplicate["name"] = json!("dup");
    let a = track_with_history(&client, &store, duplicate).await;
    let b = track(&client, json!({"to": "OPO", "depart": day(30)})).await;
    let today = chrono::Utc::now().date_naive();
    store
        .upsert_google_history("SFO", "LIS", &dates(&day(30)), &[(today, 500)])
        .await
        .unwrap();

    let body = json_of(&call(&client, "delete_trip", json!({"trip_ids": [a, 999, b]})).await);
    assert_eq!(
        statuses(&body),
        vec![
            status(a, "deleted"),
            status(999, "not_found"),
            status(b, "deleted")
        ]
    );
    assert_eq!(body["results"][0]["name"], "dup");
    assert_eq!(listed_ids(&client).await, vec![keep]);
    assert!(store.observations(a).await.unwrap().is_empty());
    assert_eq!(store.observations(keep).await.unwrap().len(), 1);
    let shared = store
        .google_history("SFO", "LIS", &dates(&day(30)))
        .await
        .unwrap();
    assert_eq!(shared.len(), 1);

    let again = call(&client, "delete_trip", json!({"trip_id": a})).await;
    assert_eq!(again.is_error, Some(true));
    assert!(text(&again).contains(&format!("no trip with id {a}")));
    assert_eq!(listed_ids(&client).await, vec![keep]);
}

#[tokio::test]
async fn crud_tool_descriptions_steer_away_from_duplicates() {
    let client = connect(FakeSource::new()).await;
    let tools = client.list_all_tools().await.unwrap();
    let description = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.description.clone())
            .unwrap()
            .to_string()
    };
    assert!(description("delete_trip").contains("\"remove\""));
    assert!(description("set_trip_active").contains("\"stop watching\""));
    assert!(description("update_trip").contains("change the dates"));
    assert!(description("update_trip").contains("\"make this 1 person\""));
    assert!(description("track_trip").contains("update_trip"));
    let instructions = client.peer_info().unwrap().instructions.clone().unwrap();
    assert!(instructions.contains("edited, paused and deleted"));
}
