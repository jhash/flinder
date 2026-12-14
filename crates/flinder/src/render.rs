use chrono::{Local, NaiveDateTime};
use flinder_core::{Itinerary, Passengers, RankedTrip};

pub use flinder_core::dates::{pair_text, trip_dates_text};

pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let widths: Vec<usize> = (0..headers.len())
        .map(|col| {
            rows.iter()
                .map(|row| row[col].chars().count())
                .chain([headers[col].chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        padded.join("  ").trim_end().to_string()
    };
    let mut out = vec![line(headers.to_vec())];
    out.extend(
        rows.iter()
            .map(|row| line(row.iter().map(String::as_str).collect())),
    );
    out.join("\n")
}

pub fn money(amount: i64) -> String {
    format!("${amount}")
}

pub fn price_text(total: i64, party: &Passengers) -> String {
    let label = party.total_label();
    match party.per_person(total) {
        Some(each) => format!("{} {label} ({} per person)", money(total), money(each)),
        None => format!("{} {label}", money(total)),
    }
}

pub fn trip_lines(ranked: &RankedTrip, place: Option<usize>, party: &Passengers) -> Vec<String> {
    let trip = &ranked.trip;
    let marker = place.map_or("BEST".to_string(), |n| format!("#{n}"));
    let mut lines = vec![format!(
        "{marker}  {} · {} effective · {}",
        price_text(ranked.cost.price, party),
        money(ranked.cost.effective),
        pair_text(&trip.dates)
    )];
    lines.push(leg_line("Out", &trip.outbound));
    if let Some(ret) = &trip.ret {
        lines.push(leg_line("Return", ret));
    }
    lines.push(labelled("Why", &ranked.cost.reason()));
    if !ranked.cost.notes.is_empty() {
        lines.push(labelled("Notes", &ranked.cost.notes.join("; ")));
    }
    let link = if trip.is_complete() {
        "Book"
    } else {
        "Pick return"
    };
    lines.push(labelled(link, &trip.booking_url));
    lines
}

fn labelled(label: &str, text: &str) -> String {
    format!("      {label:<7} {text}")
}

fn leg_line(label: &str, leg: &Itinerary) -> String {
    labelled(
        label,
        &format!(
            "{}  {}  {}  {}  {}",
            leg.times_text(),
            leg.route_text(),
            leg.airline_text(),
            leg.flight_numbers_text(),
            stops_text(leg.stops())
        ),
    )
}

pub fn stops_text(stops: u32) -> String {
    match stops {
        0 => "nonstop".to_string(),
        1 => "1 stop".to_string(),
        n => format!("{n} stops"),
    }
}

pub fn local_time(at: chrono::DateTime<chrono::Utc>) -> NaiveDateTime {
    at.with_timezone(&Local).naive_local()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_trip(complete: bool) -> RankedTrip {
        use flinder_engine::testing::{flight, pair};

        let outbound = flight(
            "JFK",
            "LAX",
            "DL1788",
            "2030-03-10 09:00",
            "2030-03-10 12:00",
            0,
        );
        let ret = flight(
            "LAX",
            "JFK",
            "DL979",
            "2030-03-17 08:00",
            "2030-03-17 16:30",
            640,
        );
        let trip = flinder_core::TripOption {
            dates: pair("2030-03-10", Some("2030-03-17")),
            outbound,
            ret: complete.then_some(ret),
            price: flinder_core::Money {
                amount: 640,
                currency: "USD".into(),
            },
            booking_url: "https://www.google.com/travel/flights/booking?tfs=abc".into(),
        };
        flinder_core::rank_trips(vec![trip], &flinder_core::Preferences::default()).remove(0)
    }

    #[test]
    fn best_trip_lines_show_both_legs_and_the_booking_link() {
        let text = trip_lines(&sample_trip(true), None, &Passengers::adults(1)).join("\n");
        assert!(text.starts_with("BEST  $640 total"), "{text}");
        assert!(text.contains("effective"), "{text}");
        assert!(text.contains("DL1788"), "{text}");
        assert!(text.contains("DL979"), "{text}");
        assert!(text.contains("Mar 17 08:00 -> 16:30"), "{text}");
        assert!(text.contains("nonstop"), "{text}");
        assert!(text.contains("Preferred airline bonus"), "{text}");
        assert!(
            text.ends_with("Book    https://www.google.com/travel/flights/booking?tfs=abc"),
            "{text}"
        );
    }

    #[test]
    fn other_trips_are_numbered_and_incomplete_ones_pick_a_return() {
        let text = trip_lines(&sample_trip(false), Some(3), &Passengers::adults(1)).join("\n");
        assert!(text.starts_with("#3  $640 total"), "{text}");
        assert!(!text.contains("DL979"), "{text}");
        assert!(text.contains("Pick return"), "{text}");
    }

    #[test]
    fn table_pads_columns_to_widest_cell() {
        let out = table(
            &["a", "bb"],
            &[
                vec!["xxx".into(), "1".into()],
                vec!["y".into(), "22".into()],
            ],
        );
        assert_eq!(out, "a    bb\nxxx  1\ny    22");
    }
}
