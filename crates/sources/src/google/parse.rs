use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use flinder_core::{Itinerary, Money, PriceInsight, SearchResult, Segment, SourceError};
use serde_json::Value;

fn at<'a>(v: &'a Value, path: &[usize]) -> Option<&'a Value> {
    path.iter()
        .try_fold(v, |cur, &i| cur.get(i))
        .filter(|v| !v.is_null())
}

fn int(v: &Value, path: &[usize]) -> Option<i64> {
    at(v, path)?.as_i64()
}

fn text(v: &Value, path: &[usize]) -> Option<String> {
    at(v, path)?.as_str().map(str::to_string)
}

fn small(v: &Value, i: usize) -> u32 {
    v.get(i)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn date_of(v: &Value) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        int(v, &[0])?.try_into().ok()?,
        int(v, &[1])?.try_into().ok()?,
        int(v, &[2])?.try_into().ok()?,
    )
}

fn datetime_of(date: &Value, time: Option<&Value>) -> Option<NaiveDateTime> {
    let (h, m) = time.map_or((0, 0), |t| (small(t, 0), small(t, 1)));
    date_of(date)?.and_hms_opt(h, m, 0)
}

fn parse_leg(leg: &Value) -> Option<Segment> {
    let carrier = text(leg, &[22, 0])?;
    let number = text(leg, &[22, 1]).unwrap_or_default();
    Some(Segment {
        from: text(leg, &[3])?,
        to: text(leg, &[6])?,
        depart: datetime_of(at(leg, &[20])?, leg.get(8))?,
        arrive: datetime_of(at(leg, &[21])?, leg.get(10))?,
        duration_min: u32::try_from(int(leg, &[11])?).ok()?,
        flight_number: format!("{carrier}{number}"),
        carrier,
    })
}

fn total_duration(segments: &[Segment]) -> u32 {
    let flying: u32 = segments.iter().map(|s| s.duration_min).sum();
    let layovers: i64 = segments
        .windows(2)
        .map(|w| (w[1].depart - w[0].arrive).num_minutes().max(0))
        .sum();
    flying + u32::try_from(layovers).unwrap_or(0)
}

fn parse_item(item: &Value, currency: &str) -> Option<Itinerary> {
    let price = int(item, &[1, 0, 1])?;
    let flight = at(item, &[0])?;
    let segments: Vec<Segment> = at(flight, &[2])?
        .as_array()?
        .iter()
        .map(parse_leg)
        .collect::<Option<_>>()?;
    if segments.is_empty() {
        return None;
    }
    let airline_names = at(flight, &[1])
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(Itinerary {
        total_duration_min: total_duration(&segments),
        segments,
        airline_names,
        price: Money {
            amount: price,
            currency: currency.to_string(),
        },
        source: "google".to_string(),
        booking_url: None,
        selected_url: None,
    })
}

fn identity(it: &Itinerary) -> Vec<(String, NaiveDateTime)> {
    it.segments
        .iter()
        .map(|s| (s.flight_number.clone(), s.depart))
        .collect()
}

fn parse_insight(payload: &Value) -> Option<PriceInsight> {
    let block = at(payload, &[5])?;
    let history = at(block, &[10, 0])
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(|p| {
                    let date = DateTime::from_timestamp_millis(int(p, &[0])?)?.date_naive();
                    Some((date, int(p, &[1])?))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(PriceInsight {
        lowest: int(block, &[1, 1]),
        typical_low: int(block, &[4, 1]),
        typical_high: int(block, &[5, 1]),
        history,
    })
}

fn payload_of(js: &str) -> Result<Value, SourceError> {
    let after = js
        .split_once("data:")
        .ok_or_else(|| SourceError::Parse("missing data marker".into()))?
        .1;
    serde_json::Deserializer::from_str(after)
        .into_iter::<Value>()
        .next()
        .ok_or_else(|| SourceError::Parse("missing data payload".into()))?
        .map_err(|e| SourceError::Parse(e.to_string()))
}

pub fn parse_ds1(js: &str, currency: &str) -> Result<SearchResult, SourceError> {
    let payload = payload_of(js)?;
    let mut seen = HashSet::new();
    let itineraries: Vec<Itinerary> = [2, 3]
        .into_iter()
        .filter_map(|section| at(&payload, &[section, 0])?.as_array())
        .flatten()
        .filter_map(|item| parse_item(item, currency))
        .filter(|it| seen.insert(identity(it)))
        .collect();
    if itineraries.is_empty() {
        return Err(SourceError::Empty);
    }
    Ok(SearchResult {
        itineraries,
        insight: parse_insight(&payload),
        google_url: None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn leg(
        from: &str,
        to: &str,
        depart: Value,
        arrive: Value,
        mins: u32,
        dates: (Value, Value),
    ) -> Value {
        let mut leg = vec![Value::Null; 23];
        leg[3] = json!(from);
        leg[6] = json!(to);
        leg[8] = depart;
        leg[10] = arrive;
        leg[11] = json!(mins);
        leg[20] = dates.0;
        leg[21] = dates.1;
        leg[22] = json!(["DL", "100", null, "Delta"]);
        Value::Array(leg)
    }

    fn item(legs: Vec<Value>, price: Option<i64>) -> Value {
        let fare = price.map_or(json!([]), |p| json!([[null, p]]));
        json!([[null, ["Delta"], legs], fare])
    }

    fn js(items: Vec<Value>, insight: Value) -> String {
        let payload = json!([null, null, [items], null, null, insight, null]);
        format!("AF({{data:{payload}, sideChannel: {{}}}});")
    }

    fn simple_leg() -> Value {
        leg(
            "JFK",
            "LAX",
            json!([8, 30]),
            json!([11, 0]),
            330,
            (json!([2026, 12, 10]), json!([2026, 12, 10])),
        )
    }

    fn segment(depart: &str, arrive: &str, mins: u32) -> Segment {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        Segment {
            from: "A".into(),
            to: "B".into(),
            depart: at(depart),
            arrive: at(arrive),
            duration_min: mins,
            carrier: "DL".into(),
            flight_number: "DL1".into(),
        }
    }

    #[test]
    fn total_duration_adds_layover() {
        let segs = [
            segment("2026-12-10 08:00", "2026-12-10 10:00", 120),
            segment("2026-12-10 11:30", "2026-12-10 14:00", 150),
        ];
        assert_eq!(total_duration(&segs), 120 + 90 + 150);
    }

    #[test]
    fn total_duration_handles_overnight_layover() {
        let segs = [
            segment("2026-12-10 20:00", "2026-12-10 22:00", 120),
            segment("2026-12-11 06:00", "2026-12-11 08:00", 120),
        ];
        assert_eq!(total_duration(&segs), 120 + 480 + 120);
    }

    #[test]
    fn total_duration_clamps_negative_layover() {
        let segs = [
            segment("2026-12-10 08:00", "2026-12-10 10:00", 120),
            segment("2026-12-10 09:00", "2026-12-10 11:00", 120),
        ];
        assert_eq!(total_duration(&segs), 240);
    }

    #[test]
    fn duplicate_items_collapse() {
        let r = parse_ds1(
            &js(
                vec![
                    item(vec![simple_leg()], Some(100)),
                    item(vec![simple_leg()], Some(100)),
                ],
                Value::Null,
            ),
            "USD",
        )
        .unwrap();
        assert_eq!(r.itineraries.len(), 1);
    }

    #[test]
    fn missing_times_default_to_midnight() {
        let l = leg(
            "JFK",
            "LAX",
            json!([null, null]),
            json!([]),
            60,
            (json!([2026, 12, 10]), json!([2026, 12, 10])),
        );
        let r = parse_ds1(&js(vec![item(vec![l], Some(100))], Value::Null), "USD").unwrap();
        let seg = &r.itineraries[0].segments[0];
        assert_eq!(seg.depart.to_string(), "2026-12-10 00:00:00");
        assert_eq!(seg.arrive.to_string(), "2026-12-10 00:00:00");
    }

    #[test]
    fn short_time_array_defaults_minutes() {
        let l = leg(
            "JFK",
            "LAX",
            json!([9]),
            json!([10, 15]),
            60,
            (json!([2026, 12, 10]), json!([2026, 12, 10])),
        );
        let r = parse_ds1(&js(vec![item(vec![l], Some(100))], Value::Null), "USD").unwrap();
        assert_eq!(
            r.itineraries[0].segments[0].depart.to_string(),
            "2026-12-10 09:00:00"
        );
    }

    #[test]
    fn item_without_price_is_skipped() {
        let r = parse_ds1(
            &js(
                vec![
                    item(vec![simple_leg()], None),
                    item(vec![simple_leg()], Some(90)),
                ],
                Value::Null,
            ),
            "USD",
        )
        .unwrap();
        assert_eq!(r.itineraries.len(), 1);
        assert_eq!(r.itineraries[0].price.amount, 90);
    }

    #[test]
    fn missing_insight_is_none() {
        let r = parse_ds1(
            &js(vec![item(vec![simple_leg()], Some(90))], Value::Null),
            "USD",
        )
        .unwrap();
        assert!(r.insight.is_none());
    }

    #[test]
    fn zero_itineraries_is_empty_error() {
        let err = parse_ds1(
            &js(vec![item(vec![simple_leg()], None)], Value::Null),
            "USD",
        )
        .unwrap_err();
        assert!(matches!(err, SourceError::Empty));
    }

    #[test]
    fn short_payload_before_busy_side_channel_is_empty_not_parse_error() {
        let js = include_str!("../../tests/fixtures/google_no_results_side_channel_ds1.js");
        let err = parse_ds1(js, "USD").unwrap_err();
        assert!(matches!(err, SourceError::Empty), "{err}");
    }

    #[test]
    fn results_survive_a_side_channel_with_commas() {
        let js = js(vec![item(vec![simple_leg()], Some(90))], Value::Null)
            .replace("sideChannel: {}", r#"sideChannel: {"a":[1,2],"b":3}"#);
        let r = parse_ds1(&js, "USD").unwrap();
        assert_eq!(r.itineraries[0].price.amount, 90);
    }

    #[test]
    fn unparseable_payload_is_parse_error() {
        let err = parse_ds1("AF({data:[1,2, sideChannel: {}});", "USD").unwrap_err();
        assert!(matches!(err, SourceError::Parse(_)));
    }
}
