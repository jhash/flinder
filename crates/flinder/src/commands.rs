use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::Local;
use flinder_analytics::{Band, BandSource};
use flinder_core::{Cabin, Passengers, PriceLevel};
use flinder_engine::{
    CacheMatch, CheckMode, CheckReport, Config, Delivery, Engine, ExploreHit, ExploreRequest,
    FALLBACK_FIX, HistoryInsights, MacNotifier, Notification, SearchOutcome, SearchRequest,
    observed_price, price_level,
};
use flinder_store::{NewTrip, Observation, Store, Trip};
use serde_json::json;

use crate::cli::{
    CheckArgs, Command, ExploreArgs, HistoryArgs, IdArgs, InstallAssetsArgs, PrefsAction,
    ScheduleAction, SearchArgs, TrackArgs, WebAction,
};
use crate::render;
use crate::schedule::{CHECK, WEB};
use crate::scheduler;
use flinder_engine::prefs_edit;

pub async fn run(command: Command) -> Result<()> {
    match command {
        Command::Search(args) => search(args).await,
        Command::Multi(args) => crate::multi::run(args, engine().await?).await,
        Command::Explore(args) => explore(args).await,
        Command::Track(args) => track(args).await,
        Command::List => list().await,
        Command::History(args) => history(args).await,
        Command::Untrack(args) => untrack(args).await,
        Command::Check(args) => check(args).await,
        Command::NotifyTest => notify_test(),
        Command::Prefs { action } => prefs(action.unwrap_or(PrefsAction::Show)).await,
        Command::Serve { port } => serve(port).await,
        Command::Mcp => flinder_mcp::serve_stdio(Arc::new(engine().await?)).await,
        Command::McpToken => mcp_token(),
        Command::InstallAssets(args) => install_assets(args),
        Command::Schedule { action } => schedule(action).await,
        Command::Web { action } => web(action),
    }
}

async fn engine() -> Result<Engine> {
    Engine::from_config(Config::load()?).await
}

async fn serve(port: Option<u16>) -> Result<()> {
    let config = Config::load()?;
    let port = port.unwrap_or(config.port);
    let engine = Engine::from_config(config).await?;
    flinder_web::serve(Arc::new(engine), port).await
}

fn mcp_token() -> Result<()> {
    let token = new_token();
    let path = Config::path();
    Config::save_mcp_token(&path, &token)?;
    println!("{token}");
    eprintln!(
        "Saved mcp_token to {}. Restart the web server (flinder web restart) to use it.",
        path.display()
    );
    Ok(())
}

fn new_token() -> String {
    use base64::Engine as _;
    let bytes: [u8; 32] = rand::random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn install_assets(args: InstallAssetsArgs) -> Result<()> {
    let target = flinder_web::installed_site_root();
    let files = crate::assets::install(&args.from, &target)?;
    println!("Installed {files} files to {}", target.display());
    Ok(())
}

async fn store() -> Result<Store> {
    Store::open(&Config::db_path()).await
}

async fn search(args: SearchArgs) -> Result<()> {
    let (to, from) = args.airports.split_last().context("missing destination")?;
    let engine = engine().await?;
    let passengers = engine
        .passengers(args.party.adults, args.party.children)
        .await?;
    let request = SearchRequest {
        max_stops: args.max_stops,
        times: Default::default(),
        origins: from.iter().map(|code| code.to_ascii_uppercase()).collect(),
        destination: to.to_ascii_uppercase(),
        dates: args.when.trip_dates(),
        cabin: args.cabin.into(),
        passengers,
    };
    let outcome = engine.search(&request).await?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        print_search(&outcome, &passengers);
    }
    Ok(())
}

fn print_search(outcome: &SearchOutcome, party: &Passengers) {
    for pair in outcome.pairs.iter().filter(|p| p.error.is_some()) {
        eprintln!(
            "{}: {}",
            render::pair_text(&pair.dates),
            pair.error.as_deref().unwrap_or_default()
        );
    }
    for error in &outcome.trip_errors {
        eprintln!("return flights for {error}");
    }
    for warning in &outcome.warnings {
        eprintln!("{warning}");
    }
    println!("{}", search_report(outcome, party));
}

fn search_report(outcome: &SearchOutcome, party: &Passengers) -> String {
    if outcome.trips.is_empty() {
        return "No results.".to_string();
    }
    let mut blocks: Vec<String> = outcome
        .trips
        .iter()
        .enumerate()
        .map(|(i, trip)| render::trip_lines(trip, (i > 0).then_some(i + 1), party).join("\n"))
        .collect();
    if let Some(url) = &outcome.google_url {
        blocks.push(format!("All flights on Google: {url}"));
    }
    blocks.join("\n\n")
}

async fn explore(args: ExploreArgs) -> Result<()> {
    let engine = engine().await?;
    let party = engine
        .passengers(args.party.adults, args.party.children)
        .await?;
    let request = ExploreRequest {
        dates: args.when.trip_dates(),
        max_price: args.max_price,
        destinations: None,
        adults: party.adults,
        children: party.children,
    };
    let hits = engine.explore(&request).await?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&hits)?);
    } else {
        print_explore(&hits, &party);
    }
    Ok(())
}

fn cached_text(hit: &ExploreHit) -> String {
    let price = hit.cached_price.map(render::money).unwrap_or_default();
    match (hit.cache, hit.cached_dates) {
        (CacheMatch::OtherDates, Some(cached)) => {
            format!("{price} for {}", render::pair_text(&cached))
        }
        (CacheMatch::MonthFallback, _) => "none in window".to_string(),
        (CacheMatch::NotCached, _) => "no cached price".to_string(),
        _ => price,
    }
}

fn print_explore(hits: &[ExploreHit], party: &Passengers) {
    if hits.is_empty() {
        println!("No results.");
        return;
    }
    let rows: Vec<Vec<String>> = hits
        .iter()
        .map(|hit| {
            let live = hit.live.as_ref();
            vec![
                hit.destination.clone(),
                render::pair_text(&hit.dates),
                cached_text(hit),
                live.map_or(String::new(), |l| render::money(l.cost.price)),
                live.map_or(String::new(), |l| render::money(l.cost.effective)),
                live.map_or(String::new(), |l| l.itinerary.airline_text()),
                live.map_or(String::new(), |l| l.itinerary.stops().to_string()),
            ]
        })
        .collect();
    let headers = [
        "to",
        "dates",
        "cached",
        "price",
        "effective",
        "airline",
        "stops",
    ];
    let scale = party.price_scale();
    if scale > 1 {
        println!(
            "Prices are the {} (cached = Travelpayouts per-person price x {scale}).",
            party.total_label()
        );
    }
    println!("{}", render::table(&headers, &rows));
}

async fn track(args: TrackArgs) -> Result<()> {
    let store = store().await?;
    let origin = args
        .from
        .map(|code| code.to_ascii_uppercase())
        .unwrap_or_default();
    let destination = args.to.to_ascii_uppercase();
    let passengers = store
        .load_prefs()
        .await?
        .passengers(args.party.adults, args.party.children)
        .validated()?;
    let name = args.name.unwrap_or_else(|| {
        let from = if origin.is_empty() { "home" } else { &origin };
        format!("{from} to {destination}")
    });
    let id = store
        .add_trip(NewTrip {
            max_stops: args.max_stops,
            times: Default::default(),
            name: name.clone(),
            origin,
            destination,
            dates: args.when.trip_dates(),
            cabin: Cabin::Economy,
            passengers,
            target_price: args.target,
            alert_below_typical: true,
            alert_drop_pct: None,
        })
        .await?;
    println!("Tracking #{id}: {name} ({})", passengers.summary());
    Ok(())
}

async fn list() -> Result<()> {
    let trips = store().await?.list_trips(false).await?;
    if trips.is_empty() {
        println!("No trips tracked.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = trips.iter().map(trip_row).collect();
    println!(
        "{}",
        render::table(
            &[
                "id", "name", "route", "dates", "party", "stops", "target", "status"
            ],
            &rows
        )
    );
    Ok(())
}

fn trip_row(trip: &Trip) -> Vec<String> {
    let from = if trip.origin.is_empty() {
        "home"
    } else {
        &trip.origin
    };
    vec![
        trip.id.to_string(),
        trip.name.clone(),
        format!("{from}-{}", trip.destination),
        render::trip_dates_text(&trip.dates),
        trip.passengers.summary(),
        trip.max_stops
            .map_or_else(|| "prefs".to_string(), |max| format!("≤{max}")),
        trip.target_price.map_or(String::new(), render::money),
        if trip.active { "active" } else { "paused" }.to_string(),
    ]
}

async fn untrack(args: IdArgs) -> Result<()> {
    let store = store().await?;
    let trip = store
        .get_trip(args.id)
        .await?
        .with_context(|| format!("no trip with id {}", args.id))?;
    store.delete_trip(args.id).await?;
    println!("Removed #{}: {}", trip.id, trip.name);
    Ok(())
}

async fn history(args: HistoryArgs) -> Result<()> {
    let store = store().await?;
    let trip = store
        .get_trip(args.id)
        .await?
        .with_context(|| format!("no trip with id {}", args.id))?;
    let observations = store.observations(args.id).await?;
    let insights = HistoryInsights::from(&observations);
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&history_json(&trip, &observations, &insights))?
        );
    } else {
        print_history(&trip, &observations, &insights);
    }
    Ok(())
}

fn level_text(observation: &Observation, price: i64) -> String {
    match price_level(observation, price) {
        Some(PriceLevel::Low) => "low",
        Some(PriceLevel::Typical) => "typical",
        Some(PriceLevel::High) => "high",
        None => "",
    }
    .to_string()
}

fn print_history(trip: &Trip, observations: &[Observation], insights: &HistoryInsights) {
    println!(
        "#{} {} ({}, {})",
        trip.id,
        trip.name,
        trip.destination,
        render::trip_dates_text(&trip.dates)
    );
    if observations.is_empty() {
        println!("No observations yet.");
    } else {
        let rows: Vec<Vec<String>> = observations.iter().map(observation_row).collect();
        let headers = ["observed", "dates", "best", "effective", "level"];
        println!("{}", render::table(&headers, &rows));
    }
    println!();
    println!("Google band:       {}", band_text(insights.band));
    println!(
        "Best depart day:   {}",
        weekday_text(insights.depart_weekday)
    );
    println!(
        "Best purchase day: {}",
        weekday_text(insights.purchase_weekday)
    );
}

fn observation_row(observation: &Observation) -> Vec<String> {
    let price = observed_price(observation);
    let effective = observation.best.as_ref().map(|b| b.cost.effective);
    vec![
        render::local_time(observation.observed_at)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        render::pair_text(&observation.dates),
        price.map_or(observation.error.clone().unwrap_or_default(), render::money),
        effective.map_or(String::new(), render::money),
        price.map_or(String::new(), |p| level_text(observation, p)),
    ]
}

fn band_text(band: Option<Band>) -> String {
    match band {
        Some(b) => {
            let source = match b.source {
                BandSource::Google => "google",
                BandSource::Observed => "observed",
            };
            format!(
                "{}-{} ({source})",
                render::money(b.low),
                render::money(b.high)
            )
        }
        None => "not enough data".to_string(),
    }
}

fn weekday_text(weekday: Option<chrono::Weekday>) -> String {
    weekday.map_or("not enough data".to_string(), |w| w.to_string())
}

fn history_json(
    trip: &Trip,
    observations: &[Observation],
    insights: &HistoryInsights,
) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = observations
        .iter()
        .map(|o| {
            json!({
                "observed_at": o.observed_at,
                "dates": o.dates,
                "cheapest_price": o.cheapest_price,
                "best": o.best,
                "typical_low": o.typical_low,
                "typical_high": o.typical_high,
                "source": o.source,
                "error": o.error,
            })
        })
        .collect();
    json!({
        "trip": {
            "id": trip.id,
            "name": trip.name,
            "origin": trip.origin,
            "destination": trip.destination,
            "dates": trip.dates,
            "passengers": trip.passengers,
            "target_price": trip.target_price,
            "active": trip.active,
        },
        "observations": rows,
        "google_band": insights.band,
        "best_depart_weekday": insights.depart_weekday,
        "best_purchase_weekday": insights.purchase_weekday,
    })
}

async fn check(args: CheckArgs) -> Result<()> {
    let mode = if args.force {
        CheckMode::Force
    } else {
        CheckMode::Scheduled
    };
    let report = engine()
        .await?
        .check(mode, Local::now(), &MacNotifier::installed())
        .await?;
    println!("{}", report_text(&report));
    Ok(())
}

fn notify_test() -> Result<()> {
    let config = Config::load()?;
    let notifier = MacNotifier::installed();
    let note = test_notification(&config);
    let delivery = notifier.send(&note)?;
    println!("{}", delivery_text(&delivery, notifier.helper(), &note));
    match delivery {
        Delivery::App => Ok(()),
        Delivery::Fallback { .. } => {
            anyhow::bail!("Flinder.app did not deliver the test notification")
        }
    }
}

fn test_notification(config: &Config) -> Notification {
    Notification {
        title: "Test notification".into(),
        body: "Flinder notifications work. Click to open your trips.".into(),
        group: "test".into(),
        url: Some(format!("{}/", config.local_url())),
    }
}

fn delivery_text(delivery: &Delivery, helper: &std::path::Path, note: &Notification) -> String {
    let helper = helper.display();
    let url = note.url.as_deref().unwrap_or("nothing");
    match delivery {
        Delivery::App => format!("delivered by: Flinder.app\nhelper: {helper}\nclick opens: {url}"),
        Delivery::Fallback { helper_error } => format!(
            "delivered by: osascript fallback (shows as Script Editor, clicks do nothing)\nhelper: {helper}\nhelper error: {helper_error}\nfix: {FALLBACK_FIX}"
        ),
    }
}

fn report_text(report: &CheckReport) -> String {
    match &report.skipped {
        Some(reason) => format!("Skipped: {reason}"),
        None => format!(
            "Checked {} trips: {} observations, {} errors, {} alerts",
            report.trips, report.observations, report.errors, report.alerts
        ),
    }
}

async fn prefs(action: PrefsAction) -> Result<()> {
    let store = store().await?;
    let mut prefs = store.load_prefs().await?;
    match action {
        PrefsAction::Show => {}
        PrefsAction::Set { key, value } => {
            prefs_edit::apply(&mut prefs, &key, &value)?;
            prefs = prefs_edit::validate(prefs)?;
            store.save_prefs(&prefs).await?;
        }
        PrefsAction::Reset => {
            prefs = Default::default();
            store.save_prefs(&prefs).await?;
        }
    }
    println!("{}", serde_json::to_string_pretty(&prefs)?);
    Ok(())
}

async fn schedule(action: ScheduleAction) -> Result<()> {
    match action {
        ScheduleAction::Install => scheduler::install(&CHECK),
        ScheduleAction::Uninstall => scheduler::uninstall(&CHECK),
        ScheduleAction::Status => scheduler::status(&store().await?).await,
    }
}

fn web(action: WebAction) -> Result<()> {
    match action {
        WebAction::Install => scheduler::install(&WEB),
        WebAction::Uninstall => scheduler::uninstall(&WEB),
        WebAction::Status => scheduler::print_agent(&WEB),
        WebAction::Restart => scheduler::restart(&WEB),
    }
}

#[cfg(test)]
mod tests {
    use flinder_core::{Preferences, TripOption, rank_trips};
    use flinder_engine::testing::{flight, pair};

    use super::*;

    #[test]
    fn test_notification_opens_the_local_trips_page() {
        let config = Config {
            port: 4000,
            web_url: Some("https://flinder.example.ts.net:8447".into()),
            ..Config::default()
        };
        let note = test_notification(&config);
        assert_eq!(note.url.as_deref(), Some("http://localhost:4000/"));
    }

    #[test]
    fn delivery_text_names_the_path_and_the_fix() {
        let note = test_notification(&Config::default());
        let helper = std::path::Path::new(
            "/Users/me/Applications/Flinder.app/Contents/MacOS/flinder-notify",
        );
        assert_eq!(
            delivery_text(&Delivery::App, helper, &note),
            "delivered by: Flinder.app\nhelper: /Users/me/Applications/Flinder.app/Contents/MacOS/flinder-notify\nclick opens: http://localhost:3210/"
        );
        let fallback = Delivery::Fallback {
            helper_error: "notifications are off".into(),
        };
        let text = delivery_text(&fallback, helper, &note);
        assert!(text.starts_with("delivered by: osascript fallback"));
        assert!(text.contains("\nhelper error: notifications are off\n"));
        assert!(text.ends_with(&format!("fix: {FALLBACK_FIX}")));
    }

    #[test]
    fn mcp_tokens_are_long_url_safe_and_fresh() {
        let token = new_token();
        assert_eq!(token.len(), 43);
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_ne!(token, new_token());
    }

    fn outcome() -> SearchOutcome {
        let dates = pair("2030-03-10", None);
        let trips = ["XX1", "XX2"]
            .into_iter()
            .enumerate()
            .map(|(i, number)| {
                let outbound = flight(
                    "JFK",
                    "LAX",
                    number,
                    "2030-03-10 09:00",
                    "2030-03-10 12:00",
                    200 + i as i64,
                );
                TripOption {
                    dates,
                    price: outbound.price.clone(),
                    outbound,
                    ret: None,
                    booking_url: format!("https://book.test/{number}"),
                }
            })
            .collect();
        let mut outcome = SearchOutcome::from_pairs(vec![]);
        outcome.trips = rank_trips(trips, &Preferences::default());
        outcome.google_url = Some("https://google.test/route".into());
        outcome
    }

    #[test]
    fn search_report_puts_the_best_trip_first_with_its_link() {
        let text = search_report(&outcome(), &Passengers::adults(1));
        assert!(text.starts_with("BEST  $200 total ·"), "{text}");
        assert!(text.contains("Book    https://book.test/XX1"), "{text}");
        assert!(text.contains("#2  $201 total"), "{text}");
        assert!(text.contains("Book    https://book.test/XX2"), "{text}");
        assert!(
            text.ends_with("All flights on Google: https://google.test/route"),
            "{text}"
        );
    }

    #[test]
    fn search_report_for_a_party_shows_the_total_and_the_per_person_price() {
        let text = search_report(&outcome(), &Passengers::adults(2));
        assert!(
            text.starts_with("BEST  $200 total for 2 adults ($100 per person) ·"),
            "{text}"
        );
    }

    #[test]
    fn search_report_without_trips_says_so() {
        assert_eq!(
            search_report(&SearchOutcome::from_pairs(vec![]), &Passengers::adults(1)),
            "No results."
        );
    }

    #[test]
    fn search_json_carries_each_booking_url() {
        let json: serde_json::Value =
            serde_json::from_str(&serde_json::to_string_pretty(&outcome()).unwrap()).unwrap();
        assert_eq!(
            json["trips"][0]["trip"]["booking_url"],
            "https://book.test/XX1"
        );
        assert_eq!(
            json["trips"][1]["trip"]["booking_url"],
            "https://book.test/XX2"
        );
    }
}
