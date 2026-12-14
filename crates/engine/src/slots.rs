use chrono::NaiveTime;
use flinder_store::Slot;

pub fn slot_for(now: NaiveTime) -> Option<Slot> {
    let hour = chrono::Timelike::hour(&now);
    match hour {
        6..=11 => Some(Slot::Morning),
        18..=23 => Some(Slot::Evening),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    fn at(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn window_boundaries() {
        assert_eq!(slot_for(at(5, 59)), None);
        assert_eq!(slot_for(at(6, 0)), Some(Slot::Morning));
        assert_eq!(slot_for(at(11, 59)), Some(Slot::Morning));
        assert_eq!(slot_for(at(12, 0)), None);
        assert_eq!(slot_for(at(17, 59)), None);
        assert_eq!(slot_for(at(18, 0)), Some(Slot::Evening));
        assert_eq!(slot_for(at(23, 59)), Some(Slot::Evening));
        assert_eq!(slot_for(at(0, 0)), None);
    }
}
