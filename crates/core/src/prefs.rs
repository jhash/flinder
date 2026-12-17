use chrono::NaiveTime;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::airport::{AirportTier, Home, HomeAirport};
use crate::itinerary::Passengers;
use crate::times::{LegTimes, TimeWindow, TripTimes};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alliance {
    SkyTeam,
    StarAlliance,
    Oneworld,
}

impl Alliance {
    pub const ALL: [Alliance; 3] = [
        Alliance::SkyTeam,
        Alliance::StarAlliance,
        Alliance::Oneworld,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Alliance::SkyTeam => "SkyTeam",
            Alliance::StarAlliance => "Star Alliance",
            Alliance::Oneworld => "oneworld",
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Alliance::SkyTeam => "sky_team",
            Alliance::StarAlliance => "star_alliance",
            Alliance::Oneworld => "oneworld",
        }
    }

    pub fn from_key(key: &str) -> Option<Alliance> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }

    pub fn members(&self) -> &'static [&'static str] {
        match self {
            Alliance::SkyTeam => &[
                "DL", "AF", "KL", "KE", "AM", "AR", "AZ", "CI", "MU", "GA", "KQ", "ME", "RO", "SV",
                "SK", "UX", "VN", "VS", "MF",
            ],
            Alliance::StarAlliance => &[
                "UA", "AC", "LH", "NH", "OS", "LX", "SN", "TP", "SQ", "TK", "ET", "NZ", "OZ", "CA",
                "AI", "SA", "MS", "LO", "OU", "A3", "BR", "CM", "TG", "ZH", "AV",
            ],
            Alliance::Oneworld => &[
                "AA", "BA", "IB", "QF", "CX", "JL", "QR", "AY", "AS", "MH", "RJ", "UL", "WY", "AT",
                "FJ",
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RedEyePolicy {
    Allow,
    Exclude,
    ExcludeUnlessLong { min_hours: u8, penalty: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    pub home: Home,
    pub currency: String,
    pub time_value_per_hour: i64,
    pub stop_penalty: i64,
    pub max_stops: Option<u8>,
    pub preferred_airlines: Vec<String>,
    pub preferred_alliances: Vec<Alliance>,
    pub airline_bonus: i64,
    pub avoided_airlines: Vec<String>,
    pub red_eye: RedEyePolicy,
    #[serde(default = "default_bedtime", with = "clock")]
    pub bedtime: NaiveTime,
    #[serde(default = "default_bedtime_buffer")]
    pub bedtime_buffer_minutes: u16,
    #[serde(default = "default_late_arrival_per_hour")]
    pub late_arrival_per_hour: i64,
    #[serde(
        default = "default_separate_ticket_buffer",
        deserialize_with = "hours_or_default"
    )]
    pub separate_ticket_buffer_hours: u16,
    #[serde(default = "default_adults")]
    pub default_adults: u8,
    #[serde(default)]
    pub default_children: u8,
    #[serde(default = "default_times")]
    pub times: TripTimes,
    #[serde(default = "default_early_late_per_hour")]
    pub early_late_per_hour: i64,
    #[serde(default)]
    pub strict: bool,
}

pub const MAX_BEDTIME_BUFFER_MINUTES: u16 = 720;
pub const MAX_SEPARATE_TICKET_BUFFER_HOURS: u16 = 48;

pub const DEFAULT_SEPARATE_TICKET_BUFFER_HOURS: u16 = 12;

fn default_separate_ticket_buffer() -> u16 {
    DEFAULT_SEPARATE_TICKET_BUFFER_HOURS
}

fn hours_or_default<'de, D: Deserializer<'de>>(input: D) -> Result<u16, D::Error> {
    Ok(Option::<u16>::deserialize(input)?.unwrap_or(DEFAULT_SEPARATE_TICKET_BUFFER_HOURS))
}

fn default_bedtime() -> NaiveTime {
    NaiveTime::from_hms_opt(23, 0, 0).expect("valid time")
}

fn default_bedtime_buffer() -> u16 {
    120
}

fn default_late_arrival_per_hour() -> i64 {
    75
}

fn default_times() -> TripTimes {
    let after_seven = LegTimes {
        depart: TimeWindow {
            after: NaiveTime::from_hms_opt(7, 0, 0),
            before: None,
        },
        ..LegTimes::default()
    };
    TripTimes {
        outbound: after_seven,
        ret: after_seven,
    }
}

fn default_early_late_per_hour() -> i64 {
    50
}

fn default_adults() -> u8 {
    1
}

pub fn parse_clock(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

mod clock {
    use super::*;

    pub fn serialize<S: Serializer>(time: &NaiveTime, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&time.format("%H:%M").to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<NaiveTime, D::Error> {
        let text = String::deserialize(input)?;
        parse_clock(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("bedtime must be HH:MM, got {text:?}")))
    }
}

impl Default for Preferences {
    fn default() -> Self {
        let airport = |code: &str, tier| HomeAirport {
            code: code.into(),
            tier,
        };
        Self {
            home: Home {
                name: "New York".into(),
                airports: vec![
                    airport("JFK", AirportTier::Preferred),
                    airport("LGA", AirportTier::Acceptable { penalty: 25 }),
                    airport("EWR", AirportTier::LastResort),
                ],
                city_code: Some("NYC".into()),
                city_entity: Some("/m/02_286".into()),
            },
            currency: "USD".into(),
            time_value_per_hour: 40,
            stop_penalty: 75,
            max_stops: None,
            preferred_airlines: vec!["DL".into(), "B6".into()],
            preferred_alliances: vec![Alliance::SkyTeam],
            airline_bonus: 40,
            avoided_airlines: vec![],
            red_eye: RedEyePolicy::ExcludeUnlessLong {
                min_hours: 8,
                penalty: 150,
            },
            bedtime: default_bedtime(),
            bedtime_buffer_minutes: default_bedtime_buffer(),
            late_arrival_per_hour: default_late_arrival_per_hour(),
            separate_ticket_buffer_hours: default_separate_ticket_buffer(),
            default_adults: default_adults(),
            default_children: 0,
            times: default_times(),
            early_late_per_hour: default_early_late_per_hour(),
            strict: false,
        }
    }
}

impl Preferences {
    pub fn favors_carrier(&self, carrier: &str) -> bool {
        self.preferred_airlines.iter().any(|a| a == carrier)
            || self
                .preferred_alliances
                .iter()
                .any(|a| a.members().contains(&carrier))
    }

    pub fn avoids_carrier(&self, carrier: &str) -> bool {
        self.avoided_airlines.iter().any(|a| a == carrier)
    }

    pub fn passengers(&self, adults: Option<u8>, children: Option<u8>) -> Passengers {
        Passengers {
            children: children.unwrap_or(self.default_children),
            ..Passengers::adults(adults.unwrap_or(self.default_adults))
        }
    }

    pub fn for_party(&self, party: &Passengers) -> Preferences {
        let seats = party.price_scale();
        let mut scaled = self.clone();
        scaled.time_value_per_hour *= seats;
        scaled.stop_penalty *= seats;
        scaled.airline_bonus *= seats;
        scaled.late_arrival_per_hour *= seats;
        scaled.early_late_per_hour *= seats;
        for airport in &mut scaled.home.airports {
            if let AirportTier::Acceptable { penalty } = &mut airport.tier {
                *penalty *= seats;
            }
        }
        if let RedEyePolicy::ExcludeUnlessLong { penalty, .. } = &mut scaled.red_eye {
            *penalty *= seats;
        }
        scaled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_ticket_buffer_defaults_to_twelve_hours_even_from_a_null() {
        assert_eq!(Preferences::default().separate_ticket_buffer_hours, 12);
        let mut saved = serde_json::to_value(Preferences::default()).unwrap();
        saved["separate_ticket_buffer_hours"] = serde_json::Value::Null;
        let prefs: Preferences = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(prefs.separate_ticket_buffer_hours, 12);
        saved
            .as_object_mut()
            .unwrap()
            .remove("separate_ticket_buffer_hours");
        let prefs: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(prefs.separate_ticket_buffer_hours, 12);
    }

    #[test]
    fn passenger_defaults_fill_in_when_missing_from_saved_preferences() {
        let mut saved = serde_json::to_value(Preferences::default()).unwrap();
        let object = saved.as_object_mut().unwrap();
        object.remove("default_adults");
        object.remove("default_children");
        let prefs: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(prefs.default_adults, 1);
        assert_eq!(prefs.default_children, 0);
    }

    #[test]
    fn time_windows_default_to_departing_after_seven() {
        let prefs = Preferences::default();
        assert_eq!(prefs.times.outbound.depart.text(), "07:00-");
        assert_eq!(prefs.times.ret.depart.text(), "07:00-");
        assert!(prefs.times.outbound.arrive.is_empty());
        assert!(prefs.times.ret.arrive.is_empty());
        assert_eq!(prefs.early_late_per_hour, 50);
        let mut saved = serde_json::to_value(&prefs).unwrap();
        let object = saved.as_object_mut().unwrap();
        object.remove("times");
        object.remove("early_late_per_hour");
        let loaded: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn passengers_fall_back_to_the_saved_defaults() {
        let prefs = Preferences {
            default_adults: 2,
            default_children: 1,
            ..Preferences::default()
        };
        let party = |adults, children| prefs.passengers(adults, children);
        assert_eq!(
            party(None, None),
            Passengers {
                children: 1,
                ..Passengers::adults(2)
            }
        );
        assert_eq!(party(Some(1), None).adults, 1);
        assert_eq!(party(Some(1), None).children, 1);
        assert_eq!(party(None, Some(0)), Passengers::adults(2));
        assert_eq!(
            Preferences::default().passengers(None, None),
            Passengers::adults(1)
        );
    }

    #[test]
    fn party_preferences_scale_every_amount_by_priced_travellers() {
        let solo = Preferences::default();
        let pair = solo.for_party(&Passengers::adults(2));
        assert_eq!(pair.time_value_per_hour, 80);
        assert_eq!(pair.stop_penalty, 150);
        assert_eq!(pair.airline_bonus, 80);
        assert_eq!(pair.late_arrival_per_hour, 150);
        assert_eq!(pair.early_late_per_hour, 100);
        assert_eq!(pair.times, solo.times);
        assert_eq!(
            pair.home.airports[1].tier,
            AirportTier::Acceptable { penalty: 50 }
        );
        assert_eq!(
            pair.red_eye,
            RedEyePolicy::ExcludeUnlessLong {
                min_hours: 8,
                penalty: 300
            }
        );
        assert_eq!(pair.bedtime, solo.bedtime);
        assert_eq!(solo.for_party(&Passengers::adults(1)), solo);
        let with_lap = Passengers {
            infants_on_lap: 1,
            ..Passengers::adults(1)
        };
        assert_eq!(solo.for_party(&with_lap), solo);
        let in_seat = Passengers {
            infants_in_seat: 1,
            ..Passengers::adults(1)
        };
        assert_eq!(solo.for_party(&in_seat), solo);
        let family = Passengers {
            children: 1,
            ..Passengers::adults(2)
        };
        assert_eq!(solo.for_party(&family).stop_penalty, 3 * solo.stop_penalty);
    }

    #[test]
    fn alliances_have_display_names_and_serde_keys() {
        let names: Vec<&str> = Alliance::ALL.iter().map(Alliance::name).collect();
        assert_eq!(names, ["SkyTeam", "Star Alliance", "oneworld"]);
        for alliance in Alliance::ALL {
            let json = serde_json::to_string(&alliance).unwrap();
            assert_eq!(json, format!("\"{}\"", alliance.key()));
            assert_eq!(Alliance::from_key(alliance.key()), Some(alliance));
        }
        assert_eq!(Alliance::from_key("galaxy"), None);
    }

    #[test]
    fn skyteam_lists_xiamenair_not_latam_ecuador() {
        let members = Alliance::SkyTeam.members();
        assert!(members.contains(&"MF"));
        assert!(!members.contains(&"XL"));
    }
}
