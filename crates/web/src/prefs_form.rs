use flinder_core::airport::KNOWN_CITIES;
use flinder_core::itinerary::MAX_PASSENGERS;
use flinder_core::places::{Metro, airline, airport, code_in};
use flinder_core::prefs::{
    MAX_BEDTIME_BUFFER_MINUTES, MAX_SEPARATE_TICKET_BUFFER_HOURS, parse_clock,
};
use flinder_core::{
    AirportTier, Alliance, Home, HomeAirport, LegTimes, Preferences, RedEyePolicy, TimeWindow,
    TripTimes,
};
use serde::{Deserialize, Serialize};

use crate::amounts::{group_thousands, parse_money};
use crate::times_input::{WINDOW_LABELS, split_window, window_text};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AirportRow {
    pub airport: String,
    pub tier: String,
    pub extra: String,
}

impl AirportRow {
    pub fn new(code: &str, tier: &AirportTier) -> Self {
        let (tier, extra) = match tier {
            AirportTier::Preferred => ("preferred", String::new()),
            AirportTier::Acceptable { penalty } => ("extra", group_thousands(*penalty)),
            AirportTier::LastResort => ("last_resort", String::new()),
            AirportTier::Never => ("never", String::new()),
        };
        Self {
            airport: airport_text(code),
            tier: tier.into(),
            extra,
        }
    }

    pub fn code(&self) -> Option<String> {
        code_in(&self.airport, 3)
    }
}

pub fn airport_text(code: &str) -> String {
    airport(code).map_or_else(|| code.to_string(), |a| a.label())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefsForm {
    pub home_name: String,
    pub city_code: String,
    pub airports: Vec<AirportRow>,
    pub preferred_airlines: Vec<String>,
    pub avoided_airlines: Vec<String>,
    pub alliances: Vec<String>,
    pub red_eye: String,
    pub red_eye_hours: String,
    pub red_eye_penalty: String,
    pub max_stops: String,
    pub bedtime: String,
    pub buffer_hours: String,
    pub buffer_minutes: String,
    pub late_arrival: String,
    pub time_value: String,
    pub stop_penalty: String,
    pub airline_bonus: String,
    pub currency: String,
    pub adults: String,
    pub children: String,
    pub separate_ticket_buffer: String,
    #[serde(deserialize_with = "window_text")]
    pub out_depart: String,
    #[serde(deserialize_with = "window_text")]
    pub out_arrive: String,
    #[serde(deserialize_with = "window_text")]
    pub ret_depart: String,
    #[serde(deserialize_with = "window_text")]
    pub ret_arrive: String,
    pub early_late: String,
    pub strict: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    HomeName,
    Airports,
    Airport(usize),
    AirportExtra(usize),
    PreferredAirlines,
    AvoidedAirlines,
    RedEye,
    RedEyeHours,
    RedEyePenalty,
    MaxStops,
    Bedtime,
    Buffer,
    LateArrival,
    TimeValue,
    StopPenalty,
    AirlineBonus,
    Currency,
    Adults,
    Children,
    SeparateTicketBuffer,
    Window(usize),
    EarlyLate,
    Strict,
}

impl Field {
    pub fn id(&self) -> String {
        let name = match self {
            Field::HomeName => "home-name",
            Field::Airports => "airports",
            Field::Airport(i) => return format!("pref-airport-{i}"),
            Field::Window(i) => return format!("pref-window-{i}"),
            Field::AirportExtra(i) => return format!("pref-airport-extra-{i}"),
            Field::PreferredAirlines => "preferred-airlines",
            Field::AvoidedAirlines => "avoided-airlines",
            Field::RedEye => "red-eye",
            Field::RedEyeHours => "red-eye-hours",
            Field::RedEyePenalty => "red-eye-penalty",
            Field::MaxStops => "max-stops",
            Field::Bedtime => "bedtime",
            Field::Buffer => "buffer",
            Field::LateArrival => "late-arrival",
            Field::TimeValue => "time-value",
            Field::StopPenalty => "stop-penalty",
            Field::AirlineBonus => "airline-bonus",
            Field::Currency => "currency",
            Field::Adults => "adults",
            Field::Children => "children",
            Field::SeparateTicketBuffer => "separate-ticket-buffer",
            Field::EarlyLate => "early-late",
            Field::Strict => "strict",
        };
        format!("pref-{name}")
    }

    pub fn label(&self) -> String {
        let label = match self {
            Field::HomeName => "Home name",
            Field::Airports => "Home airports",
            Field::Airport(i) => return format!("Airport {}", i + 1),
            Field::Window(i) => return WINDOW_LABELS[*i].to_string(),
            Field::AirportExtra(i) => return format!("Airport {} extra cost", i + 1),
            Field::PreferredAirlines => "Preferred airlines",
            Field::AvoidedAirlines => "Avoided airlines",
            Field::RedEye => "Red-eyes",
            Field::RedEyeHours => "Red-eye minimum hours",
            Field::RedEyePenalty => "Red-eye extra cost",
            Field::MaxStops => "Max stops",
            Field::Bedtime => "Bedtime",
            Field::Buffer => "Bedtime buffer",
            Field::LateArrival => "Cost of a late hour",
            Field::TimeValue => "Value of an hour",
            Field::StopPenalty => "Cost of a stop",
            Field::AirlineBonus => "Preferred airline bonus",
            Field::Currency => "Currency",
            Field::Adults => "Adults",
            Field::Children => "Children",
            Field::SeparateTicketBuffer => "Separate-ticket gap",
            Field::EarlyLate => "Cost outside your times",
            Field::Strict => "Hide flights that break these rules",
        };
        label.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub field: Field,
    pub message: String,
}

pub const CURRENCIES: [&str; 12] = [
    "USD", "EUR", "GBP", "CAD", "AUD", "NZD", "JPY", "CHF", "MXN", "SGD", "HKD", "CNY",
];

#[derive(Default)]
struct Checker {
    issues: Vec<Issue>,
}

impl Checker {
    fn fail(&mut self, field: Field, message: impl Into<String>) {
        self.issues.push(Issue {
            field,
            message: message.into(),
        });
    }

    fn money(&mut self, field: Field, text: &str) -> i64 {
        parse_money(text).unwrap_or_else(|message| {
            self.fail(field, message);
            0
        })
    }

    fn window(&mut self, index: usize, text: &str) -> TimeWindow {
        let (after, before) = split_window(text);
        let mut bound = |clock: &str| {
            if clock.is_empty() {
                return None;
            }
            let parsed = parse_clock(clock);
            if parsed.is_none() {
                self.fail(Field::Window(index), "Use times like 07:00.");
            }
            parsed
        };
        let window = TimeWindow {
            after: bound(&after),
            before: bound(&before),
        };
        if window.check().is_err() {
            self.fail(
                Field::Window(index),
                "Make \"before\" later than \"after\"; overnight windows aren't supported.",
            );
            return TimeWindow::default();
        }
        window
    }

    fn airlines(&mut self, field: Field, entries: &[String]) -> Vec<String> {
        let mut codes: Vec<String> = Vec::new();
        for entry in entries.iter().filter(|e| !e.trim().is_empty()) {
            match code_in(entry, 2) {
                Some(code) if !codes.contains(&code) => codes.push(code),
                Some(_) => {}
                None => self.fail(
                    field,
                    format!(
                        "\"{}\" isn't an airline. Pick one from the list.",
                        entry.trim()
                    ),
                ),
            }
        }
        codes
    }
}

impl PrefsForm {
    pub fn from_prefs(prefs: &Preferences) -> Self {
        let (red_eye, hours, penalty) = match &prefs.red_eye {
            RedEyePolicy::Allow => ("allow", 8, 150),
            RedEyePolicy::Exclude => ("never", 8, 150),
            RedEyePolicy::ExcludeUnlessLong { min_hours, penalty } => {
                ("long", i64::from(*min_hours), *penalty)
            }
        };
        let buffer = prefs.bedtime_buffer_minutes;
        Self {
            home_name: prefs.home.name.clone(),
            city_code: prefs.home.metro_code().unwrap_or_default().to_string(),
            airports: prefs
                .home
                .airports
                .iter()
                .map(|a| AirportRow::new(&a.code, &a.tier))
                .collect(),
            preferred_airlines: prefs.preferred_airlines.clone(),
            avoided_airlines: prefs.avoided_airlines.clone(),
            alliances: prefs
                .preferred_alliances
                .iter()
                .map(|a| a.key().to_string())
                .collect(),
            red_eye: red_eye.into(),
            red_eye_hours: hours.to_string(),
            red_eye_penalty: group_thousands(penalty),
            max_stops: prefs
                .max_stops
                .map_or("any".to_string(), |stops| stops.to_string()),
            bedtime: prefs.bedtime.format("%H:%M").to_string(),
            buffer_hours: (buffer / 60).to_string(),
            buffer_minutes: (buffer % 60).to_string(),
            late_arrival: group_thousands(prefs.late_arrival_per_hour),
            time_value: group_thousands(prefs.time_value_per_hour),
            stop_penalty: group_thousands(prefs.stop_penalty),
            airline_bonus: group_thousands(prefs.airline_bonus),
            currency: prefs.currency.clone(),
            adults: prefs.default_adults.to_string(),
            children: prefs.default_children.to_string(),
            separate_ticket_buffer: prefs.separate_ticket_buffer_hours.to_string(),
            out_depart: prefs.times.outbound.depart.text(),
            out_arrive: prefs.times.outbound.arrive.text(),
            ret_depart: prefs.times.ret.depart.text(),
            ret_arrive: prefs.times.ret.arrive.text(),
            early_late: group_thousands(prefs.early_late_per_hour),
            strict: prefs.strict,
        }
    }

    pub fn apply(&self, base: Preferences) -> Result<Preferences, Vec<Issue>> {
        let mut check = Checker::default();
        let mut prefs = base;
        let saved_city = prefs
            .home
            .city_code
            .take()
            .zip(prefs.home.city_entity.take());
        prefs.home = self.home(&mut check);
        prefs.home.city_entity = city_entity(prefs.home.city_code.as_deref(), saved_city);
        prefs.preferred_airlines =
            check.airlines(Field::PreferredAirlines, &self.preferred_airlines);
        prefs.avoided_airlines = check.airlines(Field::AvoidedAirlines, &self.avoided_airlines);
        for code in prefs
            .avoided_airlines
            .iter()
            .filter(|c| prefs.preferred_airlines.contains(c))
        {
            let name = airline(code).map_or_else(|| code.clone(), |a| a.label());
            check.fail(
                Field::AvoidedAirlines,
                format!("{name} is also a preferred airline."),
            );
        }
        prefs.preferred_alliances = Alliance::ALL
            .into_iter()
            .filter(|a| self.alliances.iter().any(|key| key == a.key()))
            .collect();
        prefs.red_eye = self.red_eye(&mut check);
        prefs.max_stops = self.max_stops(&mut check);
        match parse_clock(&self.bedtime) {
            Some(bedtime) => prefs.bedtime = bedtime,
            None => check.fail(Field::Bedtime, "Use a time like 23:00."),
        }
        prefs.bedtime_buffer_minutes = self.buffer(&mut check);
        prefs.late_arrival_per_hour = check.money(Field::LateArrival, &self.late_arrival);
        prefs.time_value_per_hour = check.money(Field::TimeValue, &self.time_value);
        prefs.stop_penalty = check.money(Field::StopPenalty, &self.stop_penalty);
        prefs.airline_bonus = check.money(Field::AirlineBonus, &self.airline_bonus);
        (prefs.default_adults, prefs.default_children) = self.party(&mut check);
        match self.separate_ticket_buffer.trim().parse::<u16>() {
            Ok(hours) if hours <= MAX_SEPARATE_TICKET_BUFFER_HOURS => {
                prefs.separate_ticket_buffer_hours = hours
            }
            _ => check.fail(
                Field::SeparateTicketBuffer,
                format!("Use 0 to {MAX_SEPARATE_TICKET_BUFFER_HOURS} hours."),
            ),
        }
        prefs.times = self.times(&mut check);
        prefs.early_late_per_hour = check.money(Field::EarlyLate, &self.early_late);
        prefs.strict = self.strict;
        prefs.currency = self.currency.trim().to_ascii_uppercase();
        if prefs.currency.len() != 3 || !prefs.currency.chars().all(|c| c.is_ascii_alphabetic()) {
            check.fail(Field::Currency, "Choose a currency.");
        }
        if check.issues.is_empty() {
            Ok(prefs)
        } else {
            Err(check.issues)
        }
    }

    pub fn windows(&self) -> [&String; 4] {
        [
            &self.out_depart,
            &self.out_arrive,
            &self.ret_depart,
            &self.ret_arrive,
        ]
    }

    fn times(&self, check: &mut Checker) -> TripTimes {
        let [out_depart, out_arrive, ret_depart, ret_arrive] = self.windows();
        TripTimes {
            outbound: LegTimes {
                depart: check.window(0, out_depart),
                arrive: check.window(1, out_arrive),
            },
            ret: LegTimes {
                depart: check.window(2, ret_depart),
                arrive: check.window(3, ret_arrive),
            },
        }
    }

    fn max_stops(&self, check: &mut Checker) -> Option<u8> {
        match self.max_stops.trim() {
            "any" => None,
            text => text.parse::<u8>().map(Some).unwrap_or_else(|_| {
                check.fail(Field::MaxStops, "Choose a number of stops.");
                None
            }),
        }
    }

    fn home(&self, check: &mut Checker) -> Home {
        let name = self.home_name.trim().to_string();
        if name.is_empty() {
            check.fail(Field::HomeName, "Give your home a name, like New York.");
        }
        let mut airports: Vec<HomeAirport> = Vec::new();
        for (i, row) in self.airports.iter().enumerate() {
            if row.airport.trim().is_empty() {
                continue;
            }
            let Some(code) = row.code() else {
                check.fail(
                    Field::Airport(i),
                    "Pick an airport from the list, or type its 3-letter code.",
                );
                continue;
            };
            if airports.iter().any(|a| a.code == code) {
                check.fail(Field::Airport(i), format!("{code} is already listed."));
                continue;
            }
            let tier = match row.tier.as_str() {
                "preferred" => AirportTier::Preferred,
                "extra" => AirportTier::Acceptable {
                    penalty: check.money(Field::AirportExtra(i), &row.extra),
                },
                "last_resort" => AirportTier::LastResort,
                _ => AirportTier::Never,
            };
            airports.push(HomeAirport { code, tier });
        }
        if airports.iter().all(|a| a.tier == AirportTier::Never) {
            check.fail(
                Field::Airports,
                "Add at least one airport you'd fly from (not Never).",
            );
        }
        Home {
            name,
            airports,
            city_code: code_in(&self.city_code, 3),
            city_entity: None,
        }
    }

    fn party(&self, check: &mut Checker) -> (u8, u8) {
        let adults = match self.adults.trim().parse::<u8>() {
            Ok(n) if (1..=MAX_PASSENGERS).contains(&n) => n,
            _ => {
                check.fail(Field::Adults, format!("Use 1 to {MAX_PASSENGERS} adults."));
                1
            }
        };
        let children = match self.children.trim().parse::<u8>() {
            Ok(n) if n < MAX_PASSENGERS => n,
            _ => {
                check.fail(
                    Field::Children,
                    format!("Use 0 to {} children.", MAX_PASSENGERS - 1),
                );
                0
            }
        };
        if u16::from(adults) + u16::from(children) > u16::from(MAX_PASSENGERS) {
            check.fail(
                Field::Children,
                format!("At most {MAX_PASSENGERS} travellers in all."),
            );
        }
        (adults, children)
    }

    fn red_eye(&self, check: &mut Checker) -> RedEyePolicy {
        match self.red_eye.as_str() {
            "allow" => RedEyePolicy::Allow,
            "never" => RedEyePolicy::Exclude,
            "long" => {
                let min_hours = match self.red_eye_hours.trim().parse::<u8>() {
                    Ok(hours) if (1..=24).contains(&hours) => hours,
                    _ => {
                        check.fail(Field::RedEyeHours, "Use 1 to 24 hours.");
                        8
                    }
                };
                let penalty = check.money(Field::RedEyePenalty, &self.red_eye_penalty);
                RedEyePolicy::ExcludeUnlessLong { min_hours, penalty }
            }
            _ => {
                check.fail(Field::RedEye, "Choose how to treat red-eyes.");
                RedEyePolicy::Exclude
            }
        }
    }

    fn buffer(&self, check: &mut Checker) -> u16 {
        let (hours, minutes) = (self.buffer_hours.trim(), self.buffer_minutes.trim());
        let (Ok(hours), Ok(minutes)) = (hours.parse::<u16>(), minutes.parse::<u16>()) else {
            check.fail(Field::Buffer, "Enter hours and minutes, like 2 and 0.");
            return 0;
        };
        if minutes > 59 {
            check.fail(Field::Buffer, "Minutes go from 0 to 59.");
            return 0;
        }
        let total = hours.saturating_mul(60).saturating_add(minutes);
        if total > MAX_BEDTIME_BUFFER_MINUTES {
            check.fail(Field::Buffer, "Keep the buffer between 0 and 12 hours.");
            return 0;
        }
        total
    }

    pub fn issues(&self) -> Vec<Issue> {
        self.apply(Preferences::default()).err().unwrap_or_default()
    }

    pub fn fill_from_metro(&mut self, metro: &Metro) {
        let existing = std::mem::take(&mut self.airports);
        self.airports = metro
            .airports
            .iter()
            .map(|code| {
                existing
                    .iter()
                    .find(|row| row.code().as_deref() == Some(*code))
                    .cloned()
                    .unwrap_or_else(|| AirportRow::new(code, &AirportTier::Preferred))
            })
            .collect();
        self.home_name = metro.name.to_string();
        self.city_code = metro.city_code.unwrap_or_default().to_string();
    }
}

fn city_entity(code: Option<&str>, saved: Option<(String, String)>) -> Option<String> {
    let code = code?;
    KNOWN_CITIES
        .iter()
        .find(|city| city.code == code)
        .map(|city| city.entity.to_string())
        .or_else(|| {
            saved
                .filter(|(saved_code, _)| saved_code == code)
                .map(|(_, entity)| entity)
        })
}

pub fn issue_text(issues: &[Issue]) -> String {
    issues
        .iter()
        .map(|issue| format!("{}: {}", issue.field.label(), issue.message))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flinder_core::places::metros;
    use flinder_core::{AirportTier, Alliance, Home, HomeAirport, RedEyePolicy};

    fn row(airport: &str, tier: &str, extra: &str) -> AirportRow {
        AirportRow {
            airport: airport.into(),
            tier: tier.into(),
            extra: extra.into(),
        }
    }

    fn defaults() -> PrefsForm {
        PrefsForm::from_prefs(&Preferences::default())
    }

    type Breaker = fn(&mut PrefsForm);

    fn message_for(form: &PrefsForm, field: Field) -> Option<String> {
        form.issues()
            .into_iter()
            .find(|issue| issue.field == field)
            .map(|issue| issue.message)
    }

    #[test]
    fn defaults_read_as_human_choices() {
        let form = defaults();
        assert_eq!(form.home_name, "New York");
        assert_eq!(form.city_code, "NYC");
        assert_eq!(
            form.airports,
            vec![
                row(
                    "John F. Kennedy International Airport (JFK)",
                    "preferred",
                    ""
                ),
                row("LaGuardia Airport (LGA)", "extra", "25"),
                row(
                    "Newark Liberty International Airport (EWR)",
                    "last_resort",
                    ""
                ),
            ]
        );
        assert_eq!(form.preferred_airlines, vec!["DL", "B6"]);
        assert_eq!(form.alliances, vec!["sky_team"]);
        assert_eq!(form.red_eye, "long");
        assert_eq!(form.red_eye_hours, "8");
        assert_eq!(form.red_eye_penalty, "150");
        assert_eq!(form.max_stops, "any");
        assert_eq!(form.bedtime, "23:00");
        assert_eq!(
            (form.buffer_hours.as_str(), form.buffer_minutes.as_str()),
            ("2", "0")
        );
        assert_eq!(form.late_arrival, "75");
        assert_eq!(form.time_value, "40");
        assert_eq!(form.stop_penalty, "75");
        assert_eq!(form.airline_bonus, "40");
        assert_eq!(form.currency, "USD");
        assert_eq!((form.adults.as_str(), form.children.as_str()), ("1", "0"));
        assert_eq!(form.separate_ticket_buffer, "12");
        assert_eq!(form.windows(), ["07:00-", "", "07:00-", ""]);
        assert_eq!(form.early_late, "50");
        assert!(!form.strict);
        assert!(form.issues().is_empty(), "{:?}", form.issues());
    }

    #[test]
    fn form_round_trips_preferences() {
        let defaults = Preferences::default();
        assert_eq!(defaults_form_applied(), defaults);
        let custom = Preferences {
            home: Home {
                name: "Bay Area".into(),
                airports: vec![
                    HomeAirport {
                        code: "SFO".into(),
                        tier: AirportTier::Preferred,
                    },
                    HomeAirport {
                        code: "OAK".into(),
                        tier: AirportTier::Acceptable { penalty: 1500 },
                    },
                    HomeAirport {
                        code: "SJC".into(),
                        tier: AirportTier::Never,
                    },
                    HomeAirport {
                        code: "QQQ".into(),
                        tier: AirportTier::LastResort,
                    },
                ],
                city_code: None,
                city_entity: None,
            },
            currency: "EUR".into(),
            time_value_per_hour: 0,
            stop_penalty: 1,
            max_stops: Some(1),
            preferred_airlines: vec![],
            preferred_alliances: vec![Alliance::StarAlliance, Alliance::Oneworld],
            airline_bonus: 0,
            avoided_airlines: vec!["NK".into(), "F9".into()],
            red_eye: RedEyePolicy::Exclude,
            bedtime: flinder_core::prefs::parse_clock("01:30").unwrap(),
            bedtime_buffer_minutes: 45,
            late_arrival_per_hour: 0,
            default_adults: 2,
            default_children: 3,
            separate_ticket_buffer_hours: 30,
            times: TripTimes {
                outbound: LegTimes {
                    depart: TimeWindow::parse("08:00-20:00").unwrap(),
                    arrive: TimeWindow::parse("-22:30").unwrap(),
                },
                ret: LegTimes::default(),
            },
            early_late_per_hour: 1250,
            strict: true,
        };
        let form = PrefsForm::from_prefs(&custom);
        assert_eq!(form.airports[3].airport, "QQQ");
        assert_eq!(form.airports[1].extra, "1,500");
        assert_eq!(form.city_code, "");
        assert_eq!(form.windows(), ["08:00-20:00", "-22:30", "", ""]);
        assert_eq!(form.early_late, "1,250");
        assert!(form.strict);
        assert_eq!(form.apply(Preferences::default()), Ok(custom.clone()));
        let allow = Preferences {
            red_eye: RedEyePolicy::Allow,
            max_stops: Some(0),
            ..custom
        };
        assert_eq!(
            PrefsForm::from_prefs(&allow).apply(Preferences::default()),
            Ok(allow)
        );
    }

    fn defaults_form_applied() -> Preferences {
        defaults().apply(Preferences::default()).unwrap()
    }

    #[test]
    fn default_travellers_are_checked_like_the_search_party() {
        let cases: [(&str, &str, Field, &str); 4] = [
            ("0", "0", Field::Adults, "Use 1 to 9 adults."),
            ("x", "0", Field::Adults, "Use 1 to 9 adults."),
            ("1", "9", Field::Children, "Use 0 to 8 children."),
            ("5", "5", Field::Children, "At most 9 travellers in all."),
        ];
        for (adults, children, field, expected) in cases {
            let mut form = defaults();
            form.adults = adults.into();
            form.children = children.into();
            assert_eq!(
                message_for(&form, field).as_deref(),
                Some(expected),
                "{adults}+{children}"
            );
        }
        let mut form = defaults();
        form.adults = "2".into();
        form.children = "1".into();
        let prefs = form.apply(Preferences::default()).unwrap();
        assert_eq!((prefs.default_adults, prefs.default_children), (2, 1));
    }

    #[test]
    fn separate_ticket_gap_is_whole_hours_up_to_two_days() {
        for (text, ok) in [
            ("0", Some(0)),
            (" 48 ", Some(48)),
            ("49", None),
            ("x", None),
            ("", None),
        ] {
            let mut form = defaults();
            form.separate_ticket_buffer = text.into();
            match ok {
                Some(hours) => assert_eq!(
                    form.apply(Preferences::default())
                        .unwrap()
                        .separate_ticket_buffer_hours,
                    hours
                ),
                None => assert_eq!(
                    message_for(&form, Field::SeparateTicketBuffer).as_deref(),
                    Some("Use 0 to 48 hours."),
                    "{text:?}"
                ),
            }
        }
    }

    #[test]
    fn the_metro_city_code_is_saved_with_its_google_city() {
        let pick = |name: &str| {
            let metro = metros().iter().find(|m| m.name == name).unwrap();
            let mut form = defaults();
            form.fill_from_metro(metro);
            form.apply(Preferences::default()).unwrap().home
        };
        let ny = pick("New York");
        assert_eq!(ny.city_code.as_deref(), Some("NYC"));
        assert_eq!(ny.city_entity.as_deref(), Some("/m/02_286"));
        let london = pick("London");
        assert_eq!(london.city_code.as_deref(), Some("LON"));
        assert_eq!(london.city_entity, None);
        let la = pick("Los Angeles");
        assert_eq!((la.city_code, la.city_entity), (None, None));
        let mut typed = defaults();
        typed.city_code = "not a code".into();
        assert_eq!(
            typed.apply(Preferences::default()).unwrap().home.city_code,
            None
        );
    }

    #[test]
    fn form_values_replace_the_saved_ones() {
        let base = Preferences {
            airline_bonus: 99,
            ..Preferences::default()
        };
        let mut form = defaults();
        form.time_value = "55".into();
        let saved = form.apply(base).unwrap();
        assert_eq!(saved.time_value_per_hour, 55);
        assert_eq!(saved.airline_bonus, 40);
    }

    #[test]
    fn typed_codes_and_formatted_amounts_are_accepted() {
        let mut form = defaults();
        form.airports = vec![row("bos", "extra", "$1,200"), row("", "preferred", "")];
        form.preferred_airlines = vec!["aa".into(), "".into(), "Delta Air Lines (DL)".into()];
        form.time_value = "1,000".into();
        let prefs = form.apply(Preferences::default()).unwrap();
        assert_eq!(
            prefs.home.airports,
            vec![HomeAirport {
                code: "BOS".into(),
                tier: AirportTier::Acceptable { penalty: 1200 },
            }]
        );
        assert_eq!(prefs.preferred_airlines, vec!["AA", "DL"]);
        assert_eq!(prefs.time_value_per_hour, 1000);
    }

    #[test]
    fn hidden_inputs_are_ignored_unless_their_option_is_chosen() {
        let mut form = defaults();
        form.red_eye = "allow".into();
        form.red_eye_hours = "".into();
        form.red_eye_penalty = "nope".into();
        form.airports[0].extra = "nope".into();
        assert!(form.issues().is_empty(), "{:?}", form.issues());
    }

    #[test]
    fn each_field_explains_what_is_wrong() {
        let cases: Vec<(Breaker, Field, &str)> = vec![
            (
                |f| f.home_name = " ".into(),
                Field::HomeName,
                "Give your home a name, like New York.",
            ),
            (
                |f| f.airports[1].airport = "kennedy".into(),
                Field::Airport(1),
                "Pick an airport from the list, or type its 3-letter code.",
            ),
            (
                |f| f.airports[1].extra = "".into(),
                Field::AirportExtra(1),
                "Enter an amount, like 25.",
            ),
            (
                |f| f.airports[1].extra = "-3".into(),
                Field::AirportExtra(1),
                "Can't be negative.",
            ),
            (
                |f| f.airports[2].airport = "JFK".into(),
                Field::Airport(2),
                "JFK is already listed.",
            ),
            (
                |f| f.airports.iter_mut().for_each(|a| a.tier = "never".into()),
                Field::Airports,
                "Add at least one airport you'd fly from (not Never).",
            ),
            (
                |f| f.airports.clear(),
                Field::Airports,
                "Add at least one airport you'd fly from (not Never).",
            ),
            (
                |f| f.preferred_airlines.push("Deltaa".into()),
                Field::PreferredAirlines,
                "\"Deltaa\" isn't an airline. Pick one from the list.",
            ),
            (
                |f| f.avoided_airlines.push("DL".into()),
                Field::AvoidedAirlines,
                "Delta Air Lines (DL) is also a preferred airline.",
            ),
            (
                |f| f.red_eye_hours = "0".into(),
                Field::RedEyeHours,
                "Use 1 to 24 hours.",
            ),
            (
                |f| f.red_eye_hours = "x".into(),
                Field::RedEyeHours,
                "Use 1 to 24 hours.",
            ),
            (
                |f| f.red_eye_penalty = "1.5".into(),
                Field::RedEyePenalty,
                "Use whole dollars, like 25.",
            ),
            (
                |f| f.red_eye = "sometimes".into(),
                Field::RedEye,
                "Choose how to treat red-eyes.",
            ),
            (
                |f| f.max_stops = "lots".into(),
                Field::MaxStops,
                "Choose a number of stops.",
            ),
            (
                |f| f.bedtime = "11pm".into(),
                Field::Bedtime,
                "Use a time like 23:00.",
            ),
            (
                |f| f.buffer_hours = "13".into(),
                Field::Buffer,
                "Keep the buffer between 0 and 12 hours.",
            ),
            (
                |f| f.buffer_minutes = "75".into(),
                Field::Buffer,
                "Minutes go from 0 to 59.",
            ),
            (
                |f| f.buffer_hours = "".into(),
                Field::Buffer,
                "Enter hours and minutes, like 2 and 0.",
            ),
            (
                |f| f.late_arrival = "".into(),
                Field::LateArrival,
                "Enter an amount, like 25.",
            ),
            (
                |f| f.time_value = "-1".into(),
                Field::TimeValue,
                "Can't be negative.",
            ),
            (
                |f| f.stop_penalty = "a lot".into(),
                Field::StopPenalty,
                "Use whole dollars, like 25.",
            ),
            (
                |f| f.airline_bonus = "".into(),
                Field::AirlineBonus,
                "Enter an amount, like 25.",
            ),
            (
                |f| f.currency = "dollars".into(),
                Field::Currency,
                "Choose a currency.",
            ),
        ];
        for (break_it, field, expected) in cases {
            let mut form = defaults();
            break_it(&mut form);
            assert_eq!(
                message_for(&form, field).as_deref(),
                Some(expected),
                "{field:?}"
            );
            assert!(form.apply(Preferences::default()).is_err(), "{field:?}");
        }
    }

    #[test]
    fn time_windows_explain_bad_times() {
        let cases: [(&str, Option<&str>); 6] = [
            ("", None),
            ("12:00-", None),
            ("-06:30", None),
            ("7am-", Some("Use times like 07:00.")),
            ("10:00-25:00", Some("Use times like 07:00.")),
            (
                "20:00-08:00",
                Some("Make \"before\" later than \"after\"; overnight windows aren't supported."),
            ),
        ];
        for (text, expected) in cases {
            let mut form = defaults();
            form.ret_arrive = text.into();
            assert_eq!(
                message_for(&form, Field::Window(3)).as_deref(),
                expected,
                "{text:?}"
            );
        }
        let mut form = defaults();
        form.out_depart = "".into();
        form.ret_arrive = "-23:00".into();
        form.early_late = "".into();
        assert_eq!(
            message_for(&form, Field::EarlyLate).as_deref(),
            Some("Enter an amount, like 25.")
        );
        form.early_late = "0".into();
        let prefs = form.apply(Preferences::default()).unwrap();
        assert!(prefs.times.outbound.depart.is_empty());
        assert_eq!(prefs.times.ret.arrive.text(), "-23:00");
        assert_eq!(prefs.early_late_per_hour, 0);
        assert_eq!(Field::Window(2).label(), "Return departs");
        assert_eq!(Field::Window(2).id(), "pref-window-2");
    }

    #[test]
    fn twelve_hour_buffer_is_the_limit() {
        let mut form = defaults();
        form.buffer_hours = "12".into();
        form.buffer_minutes = "0".into();
        assert_eq!(
            form.apply(Preferences::default())
                .unwrap()
                .bedtime_buffer_minutes,
            720
        );
        form.buffer_minutes = "15".into();
        assert_eq!(
            message_for(&form, Field::Buffer).as_deref(),
            Some("Keep the buffer between 0 and 12 hours.")
        );
    }

    #[test]
    fn issues_read_as_one_sentence_per_problem() {
        let mut form = defaults();
        form.home_name = "".into();
        form.time_value = "x".into();
        assert_eq!(
            issue_text(&form.issues()),
            "Home name: Give your home a name, like New York. Value of an hour: Use whole dollars, like 25."
        );
    }

    #[test]
    fn field_ids_are_stable_dom_ids() {
        assert_eq!(Field::HomeName.id(), "pref-home-name");
        assert_eq!(Field::Airport(2).id(), "pref-airport-2");
        assert_eq!(Field::AirportExtra(0).id(), "pref-airport-extra-0");
        assert_eq!(Field::TimeValue.id(), "pref-time-value");
    }

    #[test]
    fn picking_a_metro_fills_its_airports_and_keeps_known_tiers() {
        let la = metros().iter().find(|m| m.name == "Los Angeles").unwrap();
        let mut form = defaults();
        form.airports = vec![row("Ontario International Airport (ONT)", "never", "")];
        form.fill_from_metro(la);
        assert_eq!(form.home_name, "Los Angeles");
        assert_eq!(form.city_code, "");
        let codes: Vec<(String, String)> = form
            .airports
            .iter()
            .map(|a| (a.airport.clone(), a.tier.clone()))
            .collect();
        assert_eq!(
            codes[0],
            (
                "Los Angeles International Airport (LAX)".into(),
                "preferred".into()
            )
        );
        assert_eq!(codes.len(), 5);
        assert_eq!(
            codes[4],
            ("Ontario International Airport (ONT)".into(), "never".into())
        );
        let ny = metros().iter().find(|m| m.name == "New York").unwrap();
        form.fill_from_metro(ny);
        assert_eq!(form.city_code, "NYC");
        assert_eq!(form.airports.len(), 3);
        assert!(form.issues().is_empty());
    }

    #[test]
    fn form_posts_decode_from_bracketed_field_names() {
        #[derive(Deserialize)]
        struct Posted {
            prefs: PrefsForm,
        }
        let fields = [
            ("home_name", "Boston"),
            ("city_code", ""),
            ("airports][0][airport", "BOS"),
            ("airports][0][tier", "preferred"),
            ("airports][0][extra", ""),
            ("airports][1][airport", "Logan"),
            ("airports][1][tier", "extra"),
            ("airports][1][extra", "1%2C200"),
            ("preferred_airlines][0", "DL"),
            ("preferred_airlines][1", ""),
            ("alliances][2", "oneworld"),
            ("red_eye", "allow"),
            ("max_stops", "1"),
            ("bedtime", "22%3A00"),
            ("out_depart][after", "09%3A00"),
            ("out_depart][before", ""),
            ("ret_arrive][after", ""),
            ("ret_arrive][before", "21%3A15"),
            ("early_late", "60"),
            ("strict", "true"),
        ];
        let body: Vec<String> = fields
            .iter()
            .map(|(name, value)| format!("prefs[{name}]={value}"))
            .collect();
        let posted: Posted = serde_qs::Config::new(5, false)
            .deserialize_str(&body.join("&"))
            .unwrap();
        let form = posted.prefs;
        assert_eq!(form.airports.len(), 2);
        assert_eq!(form.airports[1].extra, "1,200");
        assert_eq!(form.alliances, vec!["oneworld"]);
        assert_eq!(form.preferred_airlines, vec!["DL", ""]);
        assert!(form.avoided_airlines.is_empty());
        assert_eq!(form.bedtime, "22:00");
        assert_eq!(form.red_eye_hours, "");
        assert_eq!(form.windows(), ["09:00-", "", "", "-21:15"]);
        assert_eq!(form.early_late, "60");
        assert!(form.strict);
    }
}
