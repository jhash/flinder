use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AirportTier {
    Preferred,
    Acceptable { penalty: i64 },
    LastResort,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeAirport {
    pub code: String,
    pub tier: AirportTier,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Home {
    pub name: String,
    pub airports: Vec<HomeAirport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city_entity: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownCity {
    pub code: &'static str,
    pub entity: &'static str,
    pub airports: &'static [&'static str],
}

pub const KNOWN_CITIES: &[KnownCity] = &[KnownCity {
    code: "NYC",
    entity: "/m/02_286",
    airports: &["JFK", "LGA", "EWR"],
}];

impl Home {
    pub fn tier_of(&self, code: &str) -> Option<&AirportTier> {
        self.airports
            .iter()
            .find(|a| a.code == code)
            .map(|a| &a.tier)
    }

    pub fn metro_code(&self) -> Option<&str> {
        self.city_code
            .as_deref()
            .or_else(|| self.known_city().map(|c| c.code))
    }

    pub fn metro_entity(&self) -> Option<&str> {
        self.city_entity
            .as_deref()
            .or_else(|| self.known_city().map(|c| c.entity))
    }

    pub fn metro_is_all_usable(&self) -> bool {
        let usable = |code: &str| self.tier_of(code).is_some_and(|t| *t != AirportTier::Never);
        let known = self
            .metro_code()
            .and_then(|code| KNOWN_CITIES.iter().find(|city| city.code == code));
        match known {
            Some(city) => city.airports.iter().all(|code| usable(code)),
            None => self.airports.iter().all(|a| a.tier != AirportTier::Never),
        }
    }

    pub fn known_city(&self) -> Option<&'static KnownCity> {
        let usable: Vec<&str> = self
            .airports
            .iter()
            .filter(|a| a.tier != AirportTier::Never)
            .map(|a| a.code.as_str())
            .collect();
        if usable.is_empty() {
            return None;
        }
        KNOWN_CITIES
            .iter()
            .find(|city| usable.iter().all(|code| city.airports.contains(code)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(codes: &[(&str, AirportTier)]) -> Home {
        Home {
            name: "Home".into(),
            airports: codes
                .iter()
                .map(|(code, tier)| HomeAirport {
                    code: (*code).into(),
                    tier: tier.clone(),
                })
                .collect(),
            city_code: None,
            city_entity: None,
        }
    }

    #[test]
    fn new_york_airports_imply_the_new_york_city() {
        let nyc = home(&[
            ("JFK", AirportTier::Preferred),
            ("EWR", AirportTier::LastResort),
            ("BOS", AirportTier::Never),
        ]);
        assert_eq!(nyc.metro_code(), Some("NYC"));
        assert_eq!(nyc.metro_entity(), Some("/m/02_286"));
    }

    #[test]
    fn other_airports_have_no_city_unless_configured() {
        let mut boston = home(&[("BOS", AirportTier::Preferred)]);
        assert_eq!(boston.metro_code(), None);
        assert_eq!(boston.metro_entity(), None);
        boston.city_code = Some("BOS".into());
        assert_eq!(boston.metro_code(), Some("BOS"));
    }

    #[test]
    fn a_never_or_missing_city_airport_makes_the_city_unsafe_to_query_whole() {
        let all = home(&[
            ("JFK", AirportTier::Preferred),
            ("LGA", AirportTier::Preferred),
            ("EWR", AirportTier::LastResort),
        ]);
        assert!(all.metro_is_all_usable());
        let never = home(&[
            ("JFK", AirportTier::Preferred),
            ("LGA", AirportTier::Preferred),
            ("EWR", AirportTier::Never),
        ]);
        assert!(!never.metro_is_all_usable());
        let missing = home(&[
            ("JFK", AirportTier::Preferred),
            ("LGA", AirportTier::Preferred),
        ]);
        assert!(!missing.metro_is_all_usable());
    }

    #[test]
    fn saved_homes_without_city_fields_still_load() {
        let json = r#"{"name":"New York","airports":[{"code":"JFK","tier":{"kind":"preferred"}}]}"#;
        let home: Home = serde_json::from_str(json).unwrap();
        assert_eq!(home.city_code, None);
        assert_eq!(home.metro_code(), Some("NYC"));
    }
}
