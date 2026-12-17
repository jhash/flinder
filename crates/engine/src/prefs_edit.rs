use anyhow::{Context, Result, bail};
use flinder_core::prefs::{
    MAX_BEDTIME_BUFFER_MINUTES, MAX_SEPARATE_TICKET_BUFFER_HOURS, parse_clock,
};
use flinder_core::{AirportTier, Alliance, Home, HomeAirport, Preferences, RedEyePolicy};

pub fn parse_home(text: &str) -> Result<Home> {
    let (name, airports) = text
        .split_once(':')
        .context("expected \"Name:JFK=preferred,LGA=25\"")?;
    let airports = airports
        .split(',')
        .map(parse_home_airport)
        .collect::<Result<Vec<_>>>()?;
    let mut home = Home {
        name: name.trim().to_string(),
        airports,
        city_code: None,
        city_entity: None,
    };
    if let Some(city) = home.known_city() {
        home.city_code = Some(city.code.into());
        home.city_entity = Some(city.entity.into());
    }
    Ok(home)
}

fn parse_home_airport(text: &str) -> Result<HomeAirport> {
    let (code, tier) = text
        .split_once('=')
        .with_context(|| format!("expected CODE=tier, got {text:?}"))?;
    Ok(HomeAirport {
        code: parse_code(code, 3)?,
        tier: parse_tier(tier.trim())?,
    })
}

fn parse_tier(text: &str) -> Result<AirportTier> {
    match text {
        "preferred" => Ok(AirportTier::Preferred),
        "last" => Ok(AirportTier::LastResort),
        "never" => Ok(AirportTier::Never),
        penalty => Ok(AirportTier::Acceptable {
            penalty: penalty.parse().with_context(|| {
                format!("tier must be preferred, last, never or a penalty, got {text:?}")
            })?,
        }),
    }
}

pub fn parse_red_eye(text: &str) -> Result<RedEyePolicy> {
    match text {
        "exclude" => return Ok(RedEyePolicy::Exclude),
        "allow" => return Ok(RedEyePolicy::Allow),
        _ => {}
    }
    let parts: Vec<&str> = text.split(':').collect();
    match parts.as_slice() {
        ["long", hours, penalty] => Ok(RedEyePolicy::ExcludeUnlessLong {
            min_hours: hours.parse().context("invalid hours")?,
            penalty: penalty.parse().context("invalid penalty")?,
        }),
        _ => bail!("red_eye must be exclude, allow or long:HOURS:PENALTY"),
    }
}

pub fn parse_airlines(text: &str) -> Result<Vec<String>> {
    text.split(',')
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(|code| parse_code(code, 2))
        .collect()
}

pub fn parse_alliances(text: &str) -> Result<Vec<Alliance>> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| match name.to_ascii_lowercase().as_str() {
            "skyteam" => Ok(Alliance::SkyTeam),
            "star" | "staralliance" => Ok(Alliance::StarAlliance),
            "oneworld" => Ok(Alliance::Oneworld),
            _ => bail!("unknown alliance {name:?}, expected skyteam, star or oneworld"),
        })
        .collect()
}

pub const KEYS: [&str; 16] = [
    "home",
    "time_value",
    "stop_penalty",
    "max_stops",
    "airlines",
    "alliances",
    "avoid",
    "red_eye",
    "bedtime",
    "bedtime_buffer",
    "late_arrival",
    "separate_ticket_buffer",
    "currency",
    "adults",
    "children",
    "strict",
];

pub fn value_text(prefs: &Preferences, key: &str) -> Option<String> {
    let text = match key {
        "home" => home_text(&prefs.home),
        "time_value" => prefs.time_value_per_hour.to_string(),
        "stop_penalty" => prefs.stop_penalty.to_string(),
        "max_stops" => prefs
            .max_stops
            .map_or("any".to_string(), |stops| stops.to_string()),
        "airlines" => prefs.preferred_airlines.join(","),
        "alliances" => prefs
            .preferred_alliances
            .iter()
            .map(alliance_text)
            .collect::<Vec<_>>()
            .join(","),
        "avoid" => prefs.avoided_airlines.join(","),
        "red_eye" => red_eye_text(&prefs.red_eye),
        "bedtime" => prefs.bedtime.format("%H:%M").to_string(),
        "bedtime_buffer" => prefs.bedtime_buffer_minutes.to_string(),
        "late_arrival" => prefs.late_arrival_per_hour.to_string(),
        "separate_ticket_buffer" => prefs.separate_ticket_buffer_hours.to_string(),
        "currency" => prefs.currency.clone(),
        "adults" => prefs.default_adults.to_string(),
        "children" => prefs.default_children.to_string(),
        "strict" => prefs.strict.to_string(),
        _ => return None,
    };
    Some(text)
}

fn home_text(home: &Home) -> String {
    let airports: Vec<String> = home
        .airports
        .iter()
        .map(|a| format!("{}={}", a.code, tier_text(&a.tier)))
        .collect();
    format!("{}:{}", home.name, airports.join(","))
}

fn tier_text(tier: &AirportTier) -> String {
    match tier {
        AirportTier::Preferred => "preferred".to_string(),
        AirportTier::Acceptable { penalty } => penalty.to_string(),
        AirportTier::LastResort => "last".to_string(),
        AirportTier::Never => "never".to_string(),
    }
}

fn alliance_text(alliance: &Alliance) -> &'static str {
    match alliance {
        Alliance::SkyTeam => "skyteam",
        Alliance::StarAlliance => "star",
        Alliance::Oneworld => "oneworld",
    }
}

fn red_eye_text(policy: &RedEyePolicy) -> String {
    match policy {
        RedEyePolicy::Allow => "allow".to_string(),
        RedEyePolicy::Exclude => "exclude".to_string(),
        RedEyePolicy::ExcludeUnlessLong { min_hours, penalty } => {
            format!("long:{min_hours}:{penalty}")
        }
    }
}

pub fn apply(prefs: &mut Preferences, key: &str, value: &str) -> Result<()> {
    let mut updated = prefs.clone();
    match key {
        "home" => updated.home = parse_home(value)?,
        "time_value" => updated.time_value_per_hour = parse_number(key, value)?,
        "stop_penalty" => updated.stop_penalty = parse_number(key, value)?,
        "max_stops" => updated.max_stops = parse_max_stops(value)?,
        "airlines" => updated.preferred_airlines = parse_airlines(value)?,
        "alliances" => updated.preferred_alliances = parse_alliances(value)?,
        "avoid" => updated.avoided_airlines = parse_airlines(value)?,
        "red_eye" => updated.red_eye = parse_red_eye(value)?,
        "bedtime" => {
            updated.bedtime = parse_clock(value)
                .with_context(|| format!("bedtime must be HH:MM, got {value:?}"))?
        }
        "bedtime_buffer" => updated.bedtime_buffer_minutes = parse_buffer(value)?,
        "late_arrival" => updated.late_arrival_per_hour = parse_number(key, value)?,
        "separate_ticket_buffer" => {
            updated.separate_ticket_buffer_hours = parse_separate_ticket_buffer(value)?
        }
        "currency" => updated.currency = parse_currency(value)?,
        "adults" => updated.default_adults = parse_count(key, value)?,
        "children" => updated.default_children = parse_count(key, value)?,
        "strict" => updated.strict = parse_flag(key, value)?,
        _ => bail!("unknown key {key:?}, expected one of {}", KEYS.join(", ")),
    }
    check_party(&updated)?;
    *prefs = updated;
    Ok(())
}

fn parse_count(key: &str, value: &str) -> Result<u8> {
    value
        .parse()
        .with_context(|| format!("{key} must be a whole number, got {value:?}"))
}

fn parse_flag(key: &str, value: &str) -> Result<bool> {
    value
        .parse()
        .with_context(|| format!("{key} must be true or false, got {value:?}"))
}

fn check_party(prefs: &Preferences) -> Result<()> {
    prefs
        .passengers(None, None)
        .validated()
        .context("default passengers")?;
    Ok(())
}

pub fn validate(mut prefs: Preferences) -> Result<Preferences> {
    prefs.home.name = prefs.home.name.trim().to_string();
    if prefs.home.name.is_empty() {
        bail!("home needs a name");
    }
    if let Some(code) = &prefs.home.city_code {
        prefs.home.city_code = Some(parse_code(code, 3)?);
    }
    for airport in &mut prefs.home.airports {
        airport.code = parse_code(&airport.code, 3)?;
        if let AirportTier::Acceptable { penalty } = airport.tier {
            non_negative("airport penalty", penalty)?;
        }
    }
    if prefs
        .home
        .airports
        .iter()
        .all(|a| a.tier == AirportTier::Never)
    {
        bail!("home needs at least one airport that is not never");
    }
    for code in prefs
        .preferred_airlines
        .iter_mut()
        .chain(prefs.avoided_airlines.iter_mut())
    {
        *code = parse_code(code, 2)?;
    }
    prefs.currency = parse_currency(&prefs.currency)?;
    non_negative("time_value", prefs.time_value_per_hour)?;
    non_negative("stop_penalty", prefs.stop_penalty)?;
    non_negative("airline_bonus", prefs.airline_bonus)?;
    non_negative("late_arrival", prefs.late_arrival_per_hour)?;
    non_negative("early_late", prefs.early_late_per_hour)?;
    for window in prefs.times.windows() {
        window.check()?;
    }
    check_buffer(prefs.bedtime_buffer_minutes)?;
    check_separate_ticket_buffer(prefs.separate_ticket_buffer_hours)?;
    check_party(&prefs)?;
    if let RedEyePolicy::ExcludeUnlessLong { penalty, .. } = prefs.red_eye {
        non_negative("red-eye penalty", penalty)?;
    }
    Ok(prefs)
}

fn parse_separate_ticket_buffer(value: &str) -> Result<u16> {
    let hours = value.parse().with_context(|| {
        format!("separate_ticket_buffer must be 0-{MAX_SEPARATE_TICKET_BUFFER_HOURS} hours, got {value:?}")
    })?;
    check_separate_ticket_buffer(hours)?;
    Ok(hours)
}

fn check_separate_ticket_buffer(hours: u16) -> Result<()> {
    if hours > MAX_SEPARATE_TICKET_BUFFER_HOURS {
        bail!(
            "separate_ticket_buffer must be 0-{MAX_SEPARATE_TICKET_BUFFER_HOURS} hours, got {hours}"
        );
    }
    Ok(())
}

fn parse_buffer(value: &str) -> Result<u16> {
    let minutes = value.parse().with_context(|| {
        format!("bedtime_buffer must be 0-{MAX_BEDTIME_BUFFER_MINUTES} minutes, got {value:?}")
    })?;
    check_buffer(minutes)?;
    Ok(minutes)
}

fn check_buffer(minutes: u16) -> Result<()> {
    if minutes > MAX_BEDTIME_BUFFER_MINUTES {
        bail!("bedtime_buffer must be 0-{MAX_BEDTIME_BUFFER_MINUTES} minutes, got {minutes}");
    }
    Ok(())
}

fn non_negative(name: &str, value: i64) -> Result<()> {
    if value < 0 {
        bail!("{name} cannot be negative, got {value}");
    }
    Ok(())
}

fn parse_currency(text: &str) -> Result<String> {
    let code = text.trim().to_ascii_uppercase();
    if code.len() != 3 || !code.chars().all(|c| c.is_ascii_alphabetic()) {
        bail!("currency must be a three-letter code like USD, got {text:?}");
    }
    Ok(code)
}

fn parse_max_stops(value: &str) -> Result<Option<u8>> {
    if value == "any" {
        return Ok(None);
    }
    Ok(Some(
        value.parse().context("max_stops must be a number or any")?,
    ))
}

fn parse_number(key: &str, value: &str) -> Result<i64> {
    value
        .parse()
        .with_context(|| format!("{key} must be a whole number, got {value:?}"))
}

fn parse_code(text: &str, len: usize) -> Result<String> {
    let code = text.trim().to_ascii_uppercase();
    if code.len() != len || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("expected a {len}-character code, got {text:?}");
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flinder_core::{AirportTier, HomeAirport};

    #[test]
    fn home_parses_name_and_tiers() {
        let home = parse_home("New York:JFK=preferred,LGA=25,EWR=last").unwrap();
        assert_eq!(home.name, "New York");
        let airport = |code: &str, tier| HomeAirport {
            code: code.into(),
            tier,
        };
        assert_eq!(
            home.airports,
            vec![
                airport("JFK", AirportTier::Preferred),
                airport("LGA", AirportTier::Acceptable { penalty: 25 }),
                airport("EWR", AirportTier::LastResort),
            ]
        );
    }

    #[test]
    fn home_keeps_the_city_of_known_airports_only() {
        let nyc = parse_home("New York:JFK=preferred,EWR=last").unwrap();
        assert_eq!(nyc.city_code.as_deref(), Some("NYC"));
        assert_eq!(nyc.city_entity.as_deref(), Some("/m/02_286"));
        let boston = parse_home("Boston:BOS=preferred").unwrap();
        assert_eq!(boston.city_code, None);
        assert_eq!(boston.city_entity, None);
    }

    #[test]
    fn validate_uppercases_and_checks_the_city_code() {
        let mut prefs = Preferences::default();
        prefs.home.city_code = Some("nyc".into());
        assert_eq!(
            validate(prefs.clone()).unwrap().home.city_code.as_deref(),
            Some("NYC")
        );
        prefs.home.city_code = Some("NEWYORK".into());
        assert!(validate(prefs).is_err());
    }

    #[test]
    fn validate_checks_time_windows_and_their_cost() {
        let negative = Preferences {
            early_late_per_hour: -1,
            ..Preferences::default()
        };
        assert!(validate(negative).is_err());
        let mut overnight = Preferences::default();
        overnight.times.ret.arrive = flinder_core::TimeWindow {
            after: parse_clock("22:00"),
            before: parse_clock("06:00"),
        };
        assert!(validate(overnight).is_err());
        assert!(validate(Preferences::default()).is_ok());
    }

    #[test]
    fn home_accepts_never_and_lowercase_codes() {
        let home = parse_home("Boston:bos=preferred,pvd=never").unwrap();
        assert_eq!(home.airports[0].code, "BOS");
        assert_eq!(home.airports[1].tier, AirportTier::Never);
    }

    #[test]
    fn home_rejects_malformed_input() {
        assert!(parse_home("JFK=preferred").is_err());
        assert!(parse_home("NYC:JFK").is_err());
        assert!(parse_home("NYC:JFK=sometimes").is_err());
        assert!(parse_home("NYC:").is_err());
        assert!(parse_home("NYC:JFKX=preferred").is_err());
    }

    #[test]
    fn red_eye_forms() {
        assert_eq!(parse_red_eye("exclude").unwrap(), RedEyePolicy::Exclude);
        assert_eq!(parse_red_eye("allow").unwrap(), RedEyePolicy::Allow);
        assert_eq!(
            parse_red_eye("long:8:150").unwrap(),
            RedEyePolicy::ExcludeUnlessLong {
                min_hours: 8,
                penalty: 150
            }
        );
        assert!(parse_red_eye("long:8").is_err());
        assert!(parse_red_eye("maybe").is_err());
    }

    #[test]
    fn airlines_are_uppercased_and_validated() {
        assert_eq!(parse_airlines("dl, B6").unwrap(), vec!["DL", "B6"]);
        assert_eq!(parse_airlines("").unwrap(), Vec::<String>::new());
        assert!(parse_airlines("DELTA").is_err());
    }

    #[test]
    fn alliances_parse_names() {
        assert_eq!(
            parse_alliances("skyteam,star").unwrap(),
            vec![Alliance::SkyTeam, Alliance::StarAlliance]
        );
        assert!(parse_alliances("galaxy").is_err());
    }

    #[test]
    fn apply_sets_numeric_and_list_keys() {
        let mut prefs = Preferences::default();
        apply(&mut prefs, "time_value", "55").unwrap();
        apply(&mut prefs, "stop_penalty", "100").unwrap();
        apply(&mut prefs, "max_stops", "1").unwrap();
        apply(&mut prefs, "airlines", "AA").unwrap();
        apply(&mut prefs, "avoid", "NK,F9").unwrap();
        apply(&mut prefs, "currency", "eur").unwrap();
        assert_eq!(prefs.time_value_per_hour, 55);
        assert_eq!(prefs.stop_penalty, 100);
        assert_eq!(prefs.max_stops, Some(1));
        assert_eq!(prefs.preferred_airlines, vec!["AA"]);
        assert_eq!(prefs.avoided_airlines, vec!["NK", "F9"]);
        assert_eq!(prefs.currency, "EUR");
        apply(&mut prefs, "max_stops", "any").unwrap();
        assert_eq!(prefs.max_stops, None);
    }

    #[test]
    fn apply_rejects_unknown_key_and_bad_value() {
        let mut prefs = Preferences::default();
        assert!(apply(&mut prefs, "colour", "blue").is_err());
        assert!(apply(&mut prefs, "time_value", "lots").is_err());
        assert!(apply(&mut prefs, "currency", "dollars").is_err());
        assert_eq!(prefs, Preferences::default());
    }

    #[test]
    fn value_text_round_trips_every_key() {
        let defaults = Preferences::default();
        let mut scrambled = Preferences {
            home: parse_home("Boston:BOS=preferred").unwrap(),
            currency: "EUR".into(),
            time_value_per_hour: 1,
            stop_penalty: 2,
            max_stops: Some(9),
            preferred_airlines: vec![],
            preferred_alliances: vec![],
            airline_bonus: defaults.airline_bonus,
            avoided_airlines: vec!["NK".into()],
            red_eye: RedEyePolicy::Allow,
            bedtime: chrono::NaiveTime::from_hms_opt(1, 30, 0).unwrap(),
            bedtime_buffer_minutes: 0,
            late_arrival_per_hour: 5,
            separate_ticket_buffer_hours: 3,
            default_adults: 4,
            default_children: 2,
            times: defaults.times,
            early_late_per_hour: defaults.early_late_per_hour,
            strict: !defaults.strict,
        };
        for key in KEYS {
            let text = value_text(&defaults, key).unwrap();
            apply(&mut scrambled, key, &text).unwrap();
        }
        assert_eq!(scrambled, defaults);
    }

    #[test]
    fn value_text_formats_defaults() {
        let prefs = Preferences::default();
        let text = |key| value_text(&prefs, key).unwrap();
        assert_eq!(text("home"), "New York:JFK=preferred,LGA=25,EWR=last");
        assert_eq!(text("max_stops"), "any");
        assert_eq!(text("alliances"), "skyteam");
        assert_eq!(text("red_eye"), "long:8:150");
        assert_eq!(text("airlines"), "DL,B6");
        assert_eq!(text("avoid"), "");
        assert_eq!(text("bedtime"), "23:00");
        assert_eq!(text("bedtime_buffer"), "120");
        assert_eq!(text("late_arrival"), "75");
        assert_eq!(text("separate_ticket_buffer"), "12");
        assert_eq!(text("adults"), "1");
        assert_eq!(text("children"), "0");
        assert_eq!(text("strict"), "false");
        assert!(value_text(&prefs, "nope").is_none());
    }

    #[test]
    fn bedtime_keys_parse_and_validate() {
        let mut prefs = Preferences::default();
        apply(&mut prefs, "bedtime", "22:30").unwrap();
        apply(&mut prefs, "bedtime_buffer", "90").unwrap();
        apply(&mut prefs, "late_arrival", "60").unwrap();
        assert_eq!(prefs.bedtime.format("%H:%M").to_string(), "22:30");
        assert_eq!(prefs.bedtime_buffer_minutes, 90);
        assert_eq!(prefs.late_arrival_per_hour, 60);
        for (key, value) in [
            ("bedtime", "10pm"),
            ("bedtime", "25:00"),
            ("bedtime_buffer", "721"),
            ("bedtime_buffer", "-5"),
            ("late_arrival", "lots"),
        ] {
            assert!(apply(&mut prefs, key, value).is_err(), "{key}={value}");
        }
        let mut negative = valid();
        negative.late_arrival_per_hour = -1;
        assert!(validate(negative).is_err());
        let mut long_buffer = valid();
        long_buffer.bedtime_buffer_minutes = 721;
        assert!(validate(long_buffer).is_err());
    }

    #[test]
    fn separate_ticket_buffer_is_hours() {
        let mut prefs = Preferences::default();
        apply(&mut prefs, "separate_ticket_buffer", "6").unwrap();
        assert_eq!(prefs.separate_ticket_buffer_hours, 6);
        assert_eq!(value_text(&prefs, "separate_ticket_buffer").unwrap(), "6");
        for value in ["49", "-1", "soon", "next-day"] {
            assert!(
                apply(&mut prefs, "separate_ticket_buffer", value).is_err(),
                "{value}"
            );
        }
        let mut wide = valid();
        wide.separate_ticket_buffer_hours = 49;
        assert!(validate(wide).is_err());
    }

    #[test]
    fn passenger_defaults_parse_and_validate() {
        let mut prefs = Preferences::default();
        apply(&mut prefs, "adults", "2").unwrap();
        apply(&mut prefs, "children", "1").unwrap();
        assert_eq!((prefs.default_adults, prefs.default_children), (2, 1));
        for (key, value) in [
            ("adults", "0"),
            ("adults", "10"),
            ("adults", "two"),
            ("children", "9"),
            ("children", "-1"),
        ] {
            assert!(apply(&mut prefs, key, value).is_err(), "{key}={value}");
        }
        apply(&mut prefs, "adults", "8").unwrap();
        assert!(apply(&mut prefs, "children", "2").is_err());
        let mut crowded = valid();
        crowded.default_adults = 9;
        crowded.default_children = 1;
        assert!(validate(crowded).is_err());
        let mut nobody = valid();
        nobody.default_adults = 0;
        assert!(validate(nobody).is_err());
    }

    fn valid() -> Preferences {
        Preferences::default()
    }

    #[test]
    fn validate_normalises_lowercase_codes() {
        let mut prefs = valid();
        prefs.home.name = "  New York ".into();
        prefs.home.airports[0].code = " jfk".into();
        prefs.preferred_airlines = vec!["dl".into()];
        prefs.avoided_airlines = vec!["nk ".into()];
        prefs.currency = "usd".into();
        let prefs = validate(prefs).unwrap();
        assert_eq!(prefs.home.name, "New York");
        assert_eq!(prefs.home.airports[0].code, "JFK");
        assert_eq!(prefs.preferred_airlines, vec!["DL"]);
        assert_eq!(prefs.avoided_airlines, vec!["NK"]);
        assert_eq!(prefs.currency, "USD");
    }

    #[test]
    fn validate_needs_a_usable_home_airport() {
        let mut empty = valid();
        empty.home.airports.clear();
        assert!(validate(empty).is_err());
        let mut never = valid();
        for airport in &mut never.home.airports {
            airport.tier = AirportTier::Never;
        }
        assert!(validate(never).is_err());
    }

    #[test]
    fn validate_rejects_bad_codes_and_currency() {
        for currency in ["US", "U$D", "dollars", "US1"] {
            let mut prefs = valid();
            prefs.currency = currency.into();
            assert!(validate(prefs).is_err(), "{currency}");
        }
        let mut airport = valid();
        airport.home.airports[0].code = "JFKX".into();
        assert!(validate(airport).is_err());
        let mut airline = valid();
        airline.preferred_airlines = vec!["DELTA".into()];
        assert!(validate(airline).is_err());
        let mut avoided = valid();
        avoided.avoided_airlines = vec!["N-".into()];
        assert!(validate(avoided).is_err());
    }

    #[test]
    fn validate_rejects_negative_costs_and_blank_home_name() {
        let cases: [fn(&mut Preferences); 6] = [
            |p| p.time_value_per_hour = -1,
            |p| p.stop_penalty = -1,
            |p| p.airline_bonus = -1,
            |p| p.home.airports[1].tier = AirportTier::Acceptable { penalty: -5 },
            |p| {
                p.red_eye = RedEyePolicy::ExcludeUnlessLong {
                    min_hours: 8,
                    penalty: -1,
                }
            },
            |p| p.home.name = "  ".into(),
        ];
        for (i, break_it) in cases.iter().enumerate() {
            let mut prefs = valid();
            break_it(&mut prefs);
            assert!(validate(prefs).is_err(), "case {i}");
        }
        assert_eq!(validate(valid()).unwrap(), valid());
    }
}
