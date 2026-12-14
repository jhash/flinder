use std::sync::OnceLock;

const AIRPORTS: &str = include_str!("../data/airports.tsv");
const COUNTRIES: &str = include_str!("../data/countries.tsv");
const AIRLINES: &str = include_str!("../data/airlines.tsv");
const METROS: &str = include_str!("../data/metros.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AirportSize {
    Large,
    Medium,
    Small,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Airport {
    pub code: &'static str,
    pub name: &'static str,
    pub city: &'static str,
    pub country: &'static str,
    pub size: AirportSize,
    keywords: &'static str,
}

impl Airport {
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, self.code)
    }

    pub fn place(&self) -> String {
        format!("{}, {}", self.city, self.country_name())
    }

    pub fn country_name(&self) -> &'static str {
        countries()
            .iter()
            .find(|(code, _)| *code == self.country)
            .map_or(self.country, |(_, name)| name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Airline {
    pub code: &'static str,
    pub name: &'static str,
}

impl Airline {
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, self.code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metro {
    pub name: &'static str,
    pub city_code: Option<&'static str>,
    pub utc_offset_minutes: i32,
    pub airports: Vec<&'static str>,
}

struct Indexed<T: 'static> {
    items: Vec<T>,
    folded: Vec<Folded>,
}

struct Folded {
    lead: String,
    words: Vec<String>,
    all: String,
}

impl Folded {
    fn new(lead: &str, rest: &[&str]) -> Self {
        let lead = fold(lead);
        let all = std::iter::once(lead.as_str())
            .chain(rest.iter().copied())
            .map(fold)
            .collect::<Vec<_>>()
            .join(" ");
        let words = all.split_whitespace().map(str::to_string).collect();
        Self { lead, words, all }
    }
}

fn rows(text: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split('\t').collect())
}

fn field(row: &[&'static str], index: usize) -> &'static str {
    row.get(index).copied().unwrap_or("")
}

fn countries() -> &'static [(&'static str, &'static str)] {
    static CELL: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    CELL.get_or_init(|| {
        rows(COUNTRIES)
            .map(|r| (field(&r, 0), field(&r, 1)))
            .collect()
    })
}

fn airport_index() -> &'static Indexed<Airport> {
    static CELL: OnceLock<Indexed<Airport>> = OnceLock::new();
    CELL.get_or_init(|| {
        let items: Vec<Airport> = rows(AIRPORTS)
            .map(|r| Airport {
                code: field(&r, 0),
                name: field(&r, 1),
                city: field(&r, 2),
                country: field(&r, 3),
                size: match field(&r, 4) {
                    "L" => AirportSize::Large,
                    "M" => AirportSize::Medium,
                    _ => AirportSize::Small,
                },
                keywords: field(&r, 5),
            })
            .collect();
        let folded = items
            .iter()
            .map(|a| {
                let metro = metro_of_airport(a.code).map_or("", |m| m.name);
                Folded::new(
                    a.city,
                    &[metro, a.name, a.code, a.country_name(), a.keywords],
                )
            })
            .collect();
        Indexed { items, folded }
    })
}

fn airline_index() -> &'static Indexed<Airline> {
    static CELL: OnceLock<Indexed<Airline>> = OnceLock::new();
    CELL.get_or_init(|| {
        let mut items: Vec<Airline> = rows(AIRLINES)
            .map(|r| Airline {
                code: field(&r, 0),
                name: field(&r, 1),
            })
            .collect();
        items.sort_by_key(|a| a.name.to_lowercase());
        let folded = items
            .iter()
            .map(|a| Folded::new(a.name, &[a.code]))
            .collect();
        Indexed { items, folded }
    })
}

fn metro_index() -> &'static Indexed<Metro> {
    static CELL: OnceLock<Indexed<Metro>> = OnceLock::new();
    CELL.get_or_init(|| {
        let items: Vec<Metro> = rows(METROS)
            .map(|r| Metro {
                name: field(&r, 0),
                city_code: Some(field(&r, 1)).filter(|code| !code.is_empty()),
                utc_offset_minutes: field(&r, 2).parse().unwrap_or(0),
                airports: field(&r, 3).split(',').collect(),
            })
            .collect();
        let folded = items.iter().map(|m| Folded::new(m.name, &[])).collect();
        Indexed { items, folded }
    })
}

pub fn airports() -> &'static [Airport] {
    &airport_index().items
}

pub fn airport(code: &str) -> Option<&'static Airport> {
    let code = code.trim().to_ascii_uppercase();
    let items = airports();
    items
        .binary_search_by(|a| a.code.cmp(code.as_str()))
        .ok()
        .map(|i| &items[i])
}

pub fn search_airports(query: &str, limit: usize) -> Vec<&'static Airport> {
    let index = airport_index();
    let codes = |a: &Airport| vec![a.code];
    let mut found = ranked(index, query, codes);
    found.sort_by_key(|(rank, a)| (*rank, a.size, metro_position(a.code), a.code));
    found.into_iter().take(limit).map(|(_, a)| a).collect()
}

fn metro_position(code: &str) -> usize {
    metro_of_airport(code)
        .and_then(|m| m.airports.iter().position(|c| *c == code))
        .unwrap_or(usize::MAX)
}

pub fn airlines() -> &'static [Airline] {
    &airline_index().items
}

pub fn airline(code: &str) -> Option<&'static Airline> {
    let code = code.trim().to_ascii_uppercase();
    airlines().iter().find(|a| a.code == code)
}

pub fn search_airlines(query: &str, limit: usize) -> Vec<&'static Airline> {
    let index = airline_index();
    if fold(query).is_empty() {
        return index.items.iter().take(limit).collect();
    }
    let mut found = ranked(index, query, |a: &Airline| vec![a.code]);
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().take(limit).map(|(_, a)| a).collect()
}

pub fn metros() -> &'static [Metro] {
    &metro_index().items
}

pub fn metro_of_airport(code: &str) -> Option<&'static Metro> {
    let code = code.trim().to_ascii_uppercase();
    metros()
        .iter()
        .find(|m| m.airports.contains(&code.as_str()))
}

pub fn search_metros(query: &str, limit: usize) -> Vec<&'static Metro> {
    let index = metro_index();
    if fold(query).is_empty() {
        return index.items.iter().take(limit).collect();
    }
    let codes = |m: &Metro| m.airports.iter().copied().chain(m.city_code).collect();
    let mut found = ranked(index, query, codes);
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().take(limit).map(|(_, m)| m).collect()
}

pub fn code_in(text: &str, len: usize) -> Option<String> {
    let text = text.trim();
    let inner = match (text.rfind('('), text.strip_suffix(')')) {
        (Some(open), Some(body)) => &body[open + 1..],
        _ => text,
    };
    let code = inner.trim().to_ascii_uppercase();
    (code.len() == len && code.chars().all(|c| c.is_ascii_alphanumeric())).then_some(code)
}

fn ranked<T>(
    index: &'static Indexed<T>,
    query: &str,
    codes: impl Fn(&T) -> Vec<&'static str>,
) -> Vec<(u8, &'static T)> {
    let query = fold(query);
    if query.is_empty() {
        return Vec::new();
    }
    let code_query = query.replace(' ', "").to_ascii_uppercase();
    index
        .items
        .iter()
        .zip(&index.folded)
        .filter_map(|(item, folded)| {
            let codes = codes(item);
            match_rank(&query, &code_query, &codes, folded).map(|rank| (rank, item))
        })
        .collect()
}

fn match_rank(query: &str, code_query: &str, codes: &[&str], folded: &Folded) -> Option<u8> {
    if codes.contains(&code_query) {
        return Some(0);
    }
    if codes.iter().any(|code| code.starts_with(code_query)) && code_query.len() < 3 {
        return Some(1);
    }
    if folded.lead.starts_with(query) {
        return Some(2);
    }
    let every_word_prefixes = query
        .split_whitespace()
        .all(|q| folded.words.iter().any(|w| w.starts_with(q)));
    if every_word_prefixes {
        return Some(3);
    }
    folded.all.contains(query).then_some(4)
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = plain_letter(c);
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

fn plain_letter(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        'ř' => 'r',
        'ţ' | 'ț' | 'ť' => 't',
        'ğ' => 'g',
        'đ' | 'ď' => 'd',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(found: Vec<&Airport>) -> Vec<&str> {
        found.iter().map(|a| a.code).collect()
    }

    #[test]
    fn every_scheduled_airport_loads_with_a_name_and_city() {
        assert!(airports().len() > 3000);
        let jfk = airport("JFK").unwrap();
        assert_eq!(jfk.name, "John F. Kennedy International Airport");
        assert_eq!(jfk.city, "New York");
        assert_eq!(jfk.country, "US");
        assert_eq!(jfk.size, AirportSize::Large);
        assert_eq!(airport("jfk"), Some(jfk));
        assert!(airport("ZZZ").is_none());
        assert!(
            airports()
                .iter()
                .all(|a| a.code.len() == 3 && !a.name.is_empty())
        );
    }

    #[test]
    fn airports_describe_themselves_for_people() {
        let jfk = airport("JFK").unwrap();
        assert_eq!(jfk.label(), "John F. Kennedy International Airport (JFK)");
        assert_eq!(jfk.country_name(), "United States");
        assert_eq!(jfk.place(), "New York, United States");
    }

    #[test]
    fn kennedy_jfk_and_new_york_all_find_jfk() {
        for query in ["kennedy", "JFK", "jfk", "new york", "New York", "john f"] {
            let found = codes(search_airports(query, 8));
            assert!(found.contains(&"JFK"), "{query}: {found:?}");
        }
        assert_eq!(codes(search_airports("JFK", 8))[0], "JFK");
        assert_eq!(codes(search_airports("kennedy", 8))[0], "JFK");
    }

    #[test]
    fn a_metro_name_finds_every_airport_in_it() {
        let found = codes(search_airports("new york", 8));
        for code in ["JFK", "LGA", "EWR"] {
            assert!(found.contains(&code), "{found:?}");
        }
    }

    #[test]
    fn exact_codes_beat_name_matches_and_big_airports_come_first() {
        let found = codes(search_airports("lax", 8));
        assert_eq!(found[0], "LAX");
        let london = codes(search_airports("london", 4));
        assert_eq!(london[0], "LHR", "{london:?}");
        assert!(search_airports("", 8).is_empty());
        assert!(search_airports("qqqqzzzz", 8).is_empty());
        assert_eq!(search_airports("a", 5).len(), 5);
    }

    #[test]
    fn a_picked_label_finds_itself_again() {
        let jfk = airport("JFK").unwrap();
        assert_eq!(codes(search_airports(&jfk.label(), 3))[0], "JFK");
        let delta = airline("DL").unwrap();
        assert_eq!(search_airlines(&delta.label(), 3)[0].code, "DL");
    }

    #[test]
    fn search_ignores_accents_and_punctuation() {
        assert!(codes(search_airports("sao paulo", 8)).contains(&"GRU"));
        assert!(codes(search_airports("São Paulo", 8)).contains(&"GRU"));
        assert!(codes(search_airports("john f. kennedy", 8)).contains(&"JFK"));
    }

    #[test]
    fn airlines_cover_every_alliance_member_and_us_carriers() {
        use crate::prefs::Alliance;
        for alliance in [
            Alliance::SkyTeam,
            Alliance::StarAlliance,
            Alliance::Oneworld,
        ] {
            for code in alliance.members() {
                assert!(airline(code).is_some(), "{code}");
            }
        }
        for code in ["B6", "WN", "NK", "F9", "AS", "HA", "DL", "UA", "AA"] {
            assert!(airline(code).is_some(), "{code}");
        }
        let delta = airline("dl").unwrap();
        assert_eq!(delta.label(), "Delta Air Lines (DL)");
    }

    #[test]
    fn airline_search_matches_codes_and_names() {
        let found: Vec<&str> = search_airlines("delta", 5).iter().map(|a| a.code).collect();
        assert_eq!(found[0], "DL");
        let found: Vec<&str> = search_airlines("B6", 5).iter().map(|a| a.code).collect();
        assert_eq!(found[0], "B6");
        let found: Vec<&str> = search_airlines("jet", 10).iter().map(|a| a.code).collect();
        assert!(found.contains(&"B6"), "{found:?}");
        let all = search_airlines("", 500);
        assert_eq!(all.len(), airlines().len());
        assert!(
            all.windows(2)
                .all(|w| w[0].name.to_lowercase() <= w[1].name.to_lowercase())
        );
    }

    #[test]
    fn metros_group_airports_and_know_city_codes() {
        let ny = metro_of_airport("EWR").unwrap();
        assert_eq!(ny.name, "New York");
        assert_eq!(ny.city_code, Some("NYC"));
        assert_eq!(ny.airports, vec!["JFK", "LGA", "EWR"]);
        assert_eq!(ny.utc_offset_minutes, -300);
        let la = metro_of_airport("BUR").unwrap();
        assert_eq!(la.airports, vec!["LAX", "BUR", "LGB", "SNA", "ONT"]);
        assert_eq!(la.city_code, None);
        assert!(metro_of_airport("ZZZ").is_none());
        for metro in metros() {
            for code in &metro.airports {
                assert!(airport(code).is_some(), "{} {code}", metro.name);
            }
        }
    }

    #[test]
    fn metro_search_finds_names_codes_and_city_codes() {
        let names = |q| -> Vec<&str> { search_metros(q, 5).iter().map(|m| m.name).collect() };
        assert_eq!(names("new")[0], "New York");
        assert_eq!(names("NYC")[0], "New York");
        assert_eq!(names("lax")[0], "Los Angeles");
        assert_eq!(names("bay")[0], "San Francisco Bay Area");
        assert_eq!(search_metros("", 500).len(), metros().len());
    }

    #[test]
    fn codes_are_read_from_labels_or_typed_codes() {
        assert_eq!(
            code_in("John F. Kennedy International Airport (JFK)", 3),
            Some("JFK".into())
        );
        assert_eq!(code_in(" jfk ", 3), Some("JFK".into()));
        assert_eq!(code_in("Delta Air Lines (DL)", 2), Some("DL".into()));
        assert_eq!(code_in("b6", 2), Some("B6".into()));
        assert_eq!(code_in("kennedy", 3), None);
        assert_eq!(code_in("", 3), None);
        assert_eq!(code_in("Delta (DLX)", 2), None);
    }
}
