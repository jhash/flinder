mod bars;
mod days;
mod grid;
mod line;

pub use bars::BarChart;
pub use days::{DayCell, DayStrip};
pub use grid::{DateGrid, GridCell};
pub use line::{LineChart, Sparkline};

pub fn scale(v: f64, domain: (f64, f64), range: (f64, f64)) -> f64 {
    let (d0, d1) = domain;
    let (r0, r1) = range;
    if (d1 - d0).abs() < f64::EPSILON {
        return (r0 + r1) / 2.0;
    }
    r0 + (v - d0) / (d1 - d0) * (r1 - r0)
}

pub fn nice_ticks(min: f64, max: f64, count: usize) -> Vec<f64> {
    let (min, max) = if (max - min).abs() < f64::EPSILON {
        let pad = (min.abs() * 0.1).max(1.0);
        (min - pad, max + pad)
    } else {
        (min, max)
    };
    let step = nice_step((max - min) / count.max(1) as f64);
    let first = (min / step).floor() as i64;
    let last = (max / step).ceil() as i64;
    (first..=last).map(|i| i as f64 * step).collect()
}

fn nice_step(raw: f64) -> f64 {
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let nice = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

pub fn heat_step(value: i64, min: i64, max: i64, steps: usize) -> usize {
    if max <= min || steps < 2 {
        return 0;
    }
    let t = (value - min) as f64 / (max - min) as f64;
    let last = steps - 1;
    ((t * last as f64).round().max(0.0) as usize).min(last)
}

pub fn money(amount: i64) -> String {
    let digits = amount.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if amount < 0 { "-" } else { "" };
    format!("{sign}${grouped}")
}

pub fn money_f64(amount: f64) -> String {
    money(amount.round() as i64)
}

fn fmt_coord(v: f64) -> String {
    format!("{v:.1}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_maps_domain_endpoints_and_midpoint() {
        assert_eq!(scale(0.0, (0.0, 10.0), (0.0, 100.0)), 0.0);
        assert_eq!(scale(10.0, (0.0, 10.0), (0.0, 100.0)), 100.0);
        assert_eq!(scale(5.0, (0.0, 10.0), (20.0, 120.0)), 70.0);
    }

    #[test]
    fn scale_supports_inverted_ranges_for_svg_y() {
        assert_eq!(scale(100.0, (100.0, 300.0), (200.0, 0.0)), 200.0);
        assert_eq!(scale(300.0, (100.0, 300.0), (200.0, 0.0)), 0.0);
        assert_eq!(scale(150.0, (100.0, 300.0), (200.0, 0.0)), 150.0);
    }

    #[test]
    fn scale_centres_a_degenerate_domain() {
        assert_eq!(scale(42.0, (42.0, 42.0), (0.0, 100.0)), 50.0);
    }

    #[test]
    fn nice_ticks_round_to_clean_steps_covering_the_data() {
        assert_eq!(
            nice_ticks(103.0, 487.0, 4),
            vec![100.0, 200.0, 300.0, 400.0, 500.0]
        );
        assert_eq!(
            nice_ticks(212.0, 238.0, 4),
            vec![210.0, 220.0, 230.0, 240.0]
        );
        assert_eq!(
            nice_ticks(200.0, 200.0, 4),
            vec![180.0, 190.0, 200.0, 210.0, 220.0]
        );
    }

    #[test]
    fn heat_step_spreads_min_to_max_over_steps() {
        assert_eq!(heat_step(100, 100, 500, 5), 0);
        assert_eq!(heat_step(500, 100, 500, 5), 4);
        assert_eq!(heat_step(300, 100, 500, 5), 2);
        assert_eq!(heat_step(149, 100, 500, 5), 0);
        assert_eq!(heat_step(250, 250, 250, 5), 0);
    }

    #[test]
    fn money_groups_thousands() {
        assert_eq!(money(212), "$212");
        assert_eq!(money(1284), "$1,284");
        assert_eq!(money(-25), "-$25");
        assert_eq!(money_f64(299.6), "$300");
    }
}
