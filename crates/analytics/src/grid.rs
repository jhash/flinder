use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCell {
    pub depart: NaiveDate,
    pub ret: Option<NaiveDate>,
    pub price: i64,
    pub source: String,
}

pub fn date_grid(cells: Vec<GridCell>) -> Vec<GridCell> {
    let mut best: BTreeMap<(NaiveDate, Option<NaiveDate>), GridCell> = BTreeMap::new();
    for cell in cells {
        match best.entry((cell.depart, cell.ret)) {
            Entry::Occupied(mut slot) if cell.price < slot.get().price => {
                slot.insert(cell);
            }
            Entry::Occupied(_) => {}
            Entry::Vacant(slot) => {
                slot.insert(cell);
            }
        }
    }
    best.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    fn cell(depart: u32, ret: Option<u32>, price: i64, source: &str) -> GridCell {
        GridCell {
            depart: d(depart),
            ret: ret.map(d),
            price,
            source: source.into(),
        }
    }

    #[test]
    fn keeps_min_per_pair_and_sorts() {
        let out = date_grid(vec![
            cell(5, Some(9), 300, "a"),
            cell(2, None, 150, "a"),
            cell(5, Some(9), 250, "b"),
            cell(2, None, 170, "b"),
            cell(2, Some(6), 400, "a"),
        ]);
        assert_eq!(
            out,
            vec![
                cell(2, None, 150, "a"),
                cell(2, Some(6), 400, "a"),
                cell(5, Some(9), 250, "b"),
            ]
        );
    }

    #[test]
    fn empty_in_empty_out() {
        assert_eq!(date_grid(vec![]), vec![]);
    }
}
