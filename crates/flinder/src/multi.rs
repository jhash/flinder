use anyhow::Result;
use flinder_core::RankedMultiCity;
use flinder_engine::{Engine, MultiCityOutcome};

use crate::cli::MultiArgs;
use crate::render::{money, stops_text};

const SEPARATE_TICKETS_WARNING: &str =
    "separate tickets: no protection if a leg is delayed; add buffer";

pub async fn run(args: MultiArgs, engine: Engine) -> Result<()> {
    let party = engine
        .passengers(args.party.adults, args.party.children)
        .await?;
    let query = args.query(party)?;
    let outcome = engine.multi_city(&query, args.max_requests).await?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
        return Ok(());
    }
    for leg in outcome.legs.iter().filter(|l| l.error.is_some()) {
        eprintln!(
            "leg {} on {}: {}",
            leg.leg + 1,
            leg.date,
            leg.error.as_deref().unwrap_or_default()
        );
    }
    println!("{}", multi_report(&outcome));
    Ok(())
}

pub fn multi_report(outcome: &MultiCityOutcome) -> String {
    let mut blocks: Vec<String> = outcome
        .one_ticket
        .iter()
        .map(|ranked| one_ticket_lines(ranked).join("\n"))
        .collect();
    blocks.extend(
        outcome
            .itineraries
            .iter()
            .enumerate()
            .map(|(i, ranked)| itinerary_lines(ranked, (i > 0).then_some(i + 1)).join("\n")),
    );
    if blocks.is_empty() {
        blocks.push("No complete itineraries.".to_string());
    }
    blocks.push(format!(
        "Searched {} of {} date combos with {} Google requests",
        outcome.plan.combos.len(),
        outcome.plan.combos_uncapped,
        outcome.requests_made
    ));
    if let Some(url) = &outcome.google_url {
        blocks.push(format!("Multi-city on Google: {url}"));
    }
    blocks.join("\n\n")
}

fn leg_lines(ranked: &RankedMultiCity) -> Vec<String> {
    ranked
        .option
        .legs
        .iter()
        .enumerate()
        .map(|(i, leg)| {
            labelled(
                &format!("Leg {}", i + 1),
                &format!(
                    "{}  {}  {}  {}  {}  {}",
                    leg.times_text(),
                    leg.route_text(),
                    leg.airline_text(),
                    leg.flight_numbers_text(),
                    stops_text(leg.stops()),
                    money(leg.price.amount)
                ),
            )
        })
        .collect()
}

fn dates_text(ranked: &RankedMultiCity) -> String {
    let dates: Vec<String> = ranked.option.dates.iter().map(|d| d.to_string()).collect();
    dates.join(" · ")
}

fn one_ticket_lines(ranked: &RankedMultiCity) -> Vec<String> {
    let airline = ranked
        .option
        .legs
        .first()
        .map(|leg| leg.airline_text())
        .unwrap_or_default();
    let mut lines = vec![format!(
        "ONE TICKET  {airline} · Google prices it · {} as separate one-ways · {}",
        money(ranked.cost.price),
        dates_text(ranked)
    )];
    lines.extend(leg_lines(ranked));
    lines.push(labelled("Book", &ranked.option.one_ticket_url));
    lines
}

fn labelled(label: &str, text: &str) -> String {
    format!("      {label:<7} {text}")
}

fn itinerary_lines(ranked: &RankedMultiCity, place: Option<usize>) -> Vec<String> {
    let option = &ranked.option;
    let marker = place.map_or("BEST".to_string(), |n| format!("#{n}"));
    let mut lines = vec![format!(
        "{marker}  {} on separate tickets · {} effective · {}",
        money(ranked.cost.price),
        money(ranked.cost.effective),
        dates_text(ranked)
    )];
    lines.extend(leg_lines(ranked));
    lines.push(labelled("Why", &ranked.cost.reason()));
    if !ranked.cost.notes.is_empty() {
        lines.push(labelled("Notes", &ranked.cost.notes.join("; ")));
    }
    lines.push(labelled("Book", "each leg separately"));
    for (i, leg) in option.legs.iter().enumerate() {
        lines.push(labelled(
            &format!("Leg {}", i + 1),
            leg.booking_url.as_deref().unwrap_or_default(),
        ));
    }
    let one_ticket = if option.carrier().is_some() {
        &option.one_ticket_url
    } else {
        &option.search_url
    };
    lines.push(labelled("1 ticket", one_ticket));
    lines.push(labelled("Warning", SEPARATE_TICKETS_WARNING));
    lines
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use flinder_core::{Money, MultiCityOption, Preferences, rank_multi_city};
    use flinder_engine::testing::flight;
    use flinder_engine::{MultiCityOutcome, MultiCityPlan};

    use super::*;
    use crate::cli::{Cli, Command};

    fn outcome() -> MultiCityOutcome {
        let mut legs = vec![
            flight(
                "JFK",
                "LAX",
                "DL1",
                "2030-03-10 09:00",
                "2030-03-10 12:00",
                250,
            ),
            flight(
                "LAX",
                "HNL",
                "HA2",
                "2030-03-13 09:00",
                "2030-03-13 12:00",
                150,
            ),
        ];
        for (i, leg) in legs.iter_mut().enumerate() {
            leg.booking_url = Some(format!("https://book.test/leg{}", i + 1));
        }
        let option = MultiCityOption {
            dates: legs.iter().map(|l| l.segments[0].depart.date()).collect(),
            legs,
            price: Money {
                amount: 400,
                currency: "USD".into(),
            },
            one_ticket_url: "https://book.test/one".into(),
            search_url: "https://google.test/multi".into(),
        };
        MultiCityOutcome {
            plan: MultiCityPlan {
                combos: vec![option.dates.clone()],
                combos_uncapped: 3,
                requests: 2,
                requests_uncapped: 6,
            },
            legs: vec![],
            one_ticket: rank_multi_city(vec![one_airline()], &Preferences::default()),
            itineraries: rank_multi_city(vec![option], &Preferences::default()),
            google_url: Some("https://google.test/multi".into()),
            requests_made: 2,
            warnings: vec![],
        }
    }

    fn one_airline() -> MultiCityOption {
        let legs = vec![
            flight(
                "JFK",
                "LAX",
                "DL1",
                "2030-03-10 09:00",
                "2030-03-10 12:00",
                250,
            ),
            flight(
                "LAX",
                "HNL",
                "DL7",
                "2030-03-13 09:00",
                "2030-03-13 12:00",
                300,
            ),
        ];
        MultiCityOption {
            dates: legs.iter().map(|l| l.segments[0].depart.date()).collect(),
            legs,
            price: Money {
                amount: 550,
                currency: "USD".into(),
            },
            one_ticket_url: "https://book.test/delta".into(),
            search_url: "https://google.test/delta".into(),
        }
    }

    #[test]
    fn report_lists_one_airline_tickets_with_their_booking_page() {
        let text = multi_report(&outcome());
        assert!(text.contains("ONE TICKET  DL Air"), "{text}");
        assert!(text.contains("DL7"), "{text}");
        assert!(text.contains("Book    https://book.test/delta"), "{text}");
        assert!(text.contains("$550 as separate one-ways"), "{text}");
    }

    #[test]
    fn report_shows_each_leg_both_ways_to_book_and_the_request_count() {
        let text = multi_report(&outcome());
        assert!(text.contains("BEST  $400 on separate tickets"), "{text}");
        assert!(text.contains("Leg 1"), "{text}");
        assert!(text.contains("HA2"), "{text}");
        assert!(text.contains("Leg 1   https://book.test/leg1"), "{text}");
        assert!(text.contains("Leg 2   https://book.test/leg2"), "{text}");
        assert!(
            text.contains("1 ticket https://google.test/multi"),
            "{text}"
        );
        assert!(
            text.contains("separate tickets: no protection if a leg is delayed; add buffer"),
            "{text}"
        );
        assert!(
            text.contains("Searched 1 of 3 date combos with 2 Google requests"),
            "{text}"
        );
        assert!(
            text.ends_with("Multi-city on Google: https://google.test/multi"),
            "{text}"
        );
    }

    #[test]
    fn report_without_itineraries_says_so() {
        let mut empty = outcome();
        empty.itineraries.clear();
        empty.one_ticket.clear();
        assert!(multi_report(&empty).starts_with("No complete itineraries."));
    }

    #[test]
    fn cli_takes_repeated_legs_and_stays() {
        let soon = chrono::Local::now().date_naive() + chrono::Days::new(60);
        let first = format!("home-LAX@{soon}");
        let cli = Cli::try_parse_from([
            "flinder", "multi", "--leg", &first, "--leg", "LAX-HNL", "--leg", "HNL-home", "--stay",
            "LAX=2-4", "--stay", "HNL=9-10", "--adults", "2",
        ])
        .unwrap();
        let Command::Multi(args) = cli.command else {
            panic!("expected the multi command");
        };
        let party = flinder_core::Passengers::adults(args.party.adults.unwrap());
        let query = args.query(party).unwrap();
        assert_eq!(query.legs.len(), 3);
        assert_eq!(query.passengers.adults, 2);
        assert_eq!(query.legs[1].stay.unwrap().max_nights, 4);
        assert_eq!(query.legs[2].stay.unwrap().min_nights, 9);
        assert!(Cli::try_parse_from(["flinder", "multi", "--leg", "LAXHNL"]).is_err());
    }
}
