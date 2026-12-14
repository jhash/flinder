use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use super::{fmt_coord, heat_step, money};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayCell {
    pub date: String,
    pub week: usize,
    pub weekday: usize,
    pub price: i64,
    pub stops: u8,
    pub route: String,
    pub in_window: bool,
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const HEAD: f64 = 20.0;
const CELL_W: f64 = 54.0;
const CELL_H: f64 = 36.0;
const GAP: f64 = 2.0;
const LEGEND: f64 = 40.0;
const STEPS: usize = 5;
const SWATCH: f64 = 20.0;
const LEGEND_X: f64 = 44.0;
const DISPLAY_SCALE: f64 = 1.25;

fn day_of_month(iso: &str) -> u32 {
    iso.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(0)
}

fn month_name(iso: &str) -> &'static str {
    iso.get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| MONTHS.get(m.wrapping_sub(1)))
        .copied()
        .unwrap_or("")
}

fn day_label(cell: &DayCell, first: bool) -> String {
    let day = day_of_month(&cell.date);
    if first || day == 1 {
        format!("{day} {}", month_name(&cell.date))
    } else {
        day.to_string()
    }
}

fn stops_text(stops: u8) -> String {
    match stops {
        0 => "nonstop".to_string(),
        1 => "1 stop".to_string(),
        n => format!("{n} stops"),
    }
}

fn cell_title(cell: &DayCell) -> String {
    let weekday = WEEKDAYS.get(cell.weekday).copied().unwrap_or("");
    let window = if cell.in_window {
        ", in your search"
    } else {
        ""
    };
    format!(
        "{weekday} {} {}: {}, {}, {}{window}",
        month_name(&cell.date),
        day_of_month(&cell.date),
        money(cell.price),
        stops_text(cell.stops),
        cell.route
    )
}

#[component]
pub fn DayStrip(cells: Vec<DayCell>, label: String) -> impl IntoView {
    if cells.is_empty() {
        return view! { <p class="empty">"No cached prices for these months."</p> }.into_any();
    }
    let min = cells.iter().map(|c| c.price).min().unwrap_or(0);
    let max = cells.iter().map(|c| c.price).max().unwrap_or(0);
    let weeks = cells.iter().map(|c| c.week).max().unwrap_or(0) + 1;
    let legend_end = LEGEND_X + STEPS as f64 * (SWATCH + GAP);
    let width = (7.0 * CELL_W).max(legend_end + 200.0);
    let grid_bottom = HEAD + weeks as f64 * CELL_H;
    let height = grid_bottom + LEGEND;

    let heads = WEEKDAYS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let x = CELL_W * (i as f64 + 0.5);
            view! { <text class="tick" x=fmt_coord(x) y="14" text-anchor="middle">{*name}</text> }
        })
        .collect_view();

    let squares = cells
        .iter()
        .enumerate()
        .map(|(i, cell)| {
            let x = cell.weekday as f64 * CELL_W;
            let y = HEAD + cell.week as f64 * CELL_H;
            let step = heat_step(cell.price, min, max, STEPS);
            let class = if cell.in_window {
                format!("cell heat-{step} in-window")
            } else {
                format!("cell heat-{step}")
            };
            view! {
                <g class="hit cell-hit">
                    <rect class=class x=fmt_coord(x + GAP / 2.0) y=fmt_coord(y + GAP / 2.0) width=fmt_coord(CELL_W - GAP) height=fmt_coord(CELL_H - GAP) rx="4"></rect>
                    <text class=format!("cell-day ink-{step}") x=fmt_coord(x + 6.0) y=fmt_coord(y + 13.0)>{day_label(cell, i == 0)}</text>
                    <text class=format!("cell-label ink-{step}") x=fmt_coord(x + CELL_W / 2.0) y=fmt_coord(y + CELL_H - 8.0) text-anchor="middle">{money(cell.price)}</text>
                    <title>{cell_title(cell)}</title>
                </g>
            }
        })
        .collect_view();

    let legend_y = grid_bottom + 12.0;
    let swatches = (0..STEPS)
        .map(|step| {
            view! {
                <rect class=format!("swatch heat-{step}") x=fmt_coord(LEGEND_X + step as f64 * (SWATCH + GAP)) y=fmt_coord(legend_y) width=fmt_coord(SWATCH) height="10" rx="2"></rect>
            }
        })
        .collect_view();
    let key_x = legend_end + 52.0;

    view! {
        <figure class="chart grid-chart">
            <svg class="grid-svg" viewBox=format!("0 0 {width} {height}") width=fmt_coord(width * DISPLAY_SCALE) role="img" aria-label=label>
                {heads}
                {squares}
                <text class="tick" x=fmt_coord(LEGEND_X - 6.0) y=fmt_coord(legend_y + 9.0) text-anchor="end">{money(min)}</text>
                {swatches}
                <text class="tick" x=fmt_coord(legend_end + 4.0) y=fmt_coord(legend_y + 9.0)>{money(max)}</text>
                <rect class="swatch key in-window" x=fmt_coord(key_x) y=fmt_coord(legend_y) width="14" height="10" rx="2"></rect>
                <text class="tick" x=fmt_coord(key_x + 20.0) y=fmt_coord(legend_y + 9.0)>"your dates"</text>
            </svg>
        </figure>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    fn cell(date: &str, week: usize, weekday: usize, price: i64, in_window: bool) -> DayCell {
        DayCell {
            date: date.into(),
            week,
            weekday,
            price,
            stops: 1,
            route: "NYC→LAX".into(),
            in_window,
        }
    }

    #[test]
    fn colours_days_and_outlines_the_requested_window() {
        let cells = vec![
            cell("2026-12-01", 0, 1, 143, false),
            cell("2026-12-19", 2, 5, 250, true),
            cell("2026-12-20", 2, 6, 343, true),
        ];
        let html = view! { <DayStrip cells=cells label="Cheapest days".to_string() /> }.to_html();
        assert!(html.contains("<svg"), "{html}");
        assert!(html.contains("class=\"cell heat-0\""), "{html}");
        assert!(html.contains("class=\"cell heat-4 in-window\""), "{html}");
        assert_eq!(html.matches("in-window\"").count(), 3, "{html}");
        assert!(
            html.contains("<title>Sat Dec 19: $250, 1 stop, NYC→LAX, in your search</title>"),
            "{html}"
        );
        assert!(html.contains(">1 Dec<"), "{html}");
        assert!(html.contains(">19<"), "{html}");
    }

    #[test]
    fn empty_strip_renders_an_empty_state() {
        let html = view! { <DayStrip cells=vec![] label="x".to_string() /> }.to_html();
        assert!(!html.contains("<svg"), "{html}");
    }
}
