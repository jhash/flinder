use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use super::{fmt_coord, heat_step, money};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridCell {
    pub depart: String,
    pub ret: Option<String>,
    pub price: i64,
}

const ROW_HEADER: f64 = 56.0;
const COL_HEADER: f64 = 24.0;
const CELL_W: f64 = 54.0;
const CELL_H: f64 = 28.0;
const GAP: f64 = 2.0;
const LEGEND: f64 = 40.0;
const STEPS: usize = 5;
const SWATCH: f64 = 20.0;
const DISPLAY_SCALE: f64 = 1.25;

fn short_date(iso: &str) -> String {
    iso.get(5..).unwrap_or(iso).to_string()
}

fn column_title(ret: &Option<String>) -> String {
    ret.as_deref().map_or("one-way".to_string(), short_date)
}

fn cell_title(cell: &GridCell) -> String {
    let dates = match &cell.ret {
        Some(ret) => format!("{} → {}", short_date(&cell.depart), short_date(ret)),
        None => short_date(&cell.depart),
    };
    format!("{dates}: {}", money(cell.price))
}

fn distinct<T: Ord + Clone>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.collect();
    items.sort();
    items.dedup();
    items
}

#[component]
pub fn DateGrid(cells: Vec<GridCell>, label: String) -> impl IntoView {
    if cells.is_empty() {
        return view! { <p class="empty">"No priced dates yet."</p> }.into_any();
    }
    let departs = distinct(cells.iter().map(|c| c.depart.clone()));
    let returns = distinct(cells.iter().map(|c| c.ret.clone()));
    let min = cells.iter().map(|c| c.price).min().unwrap_or(0);
    let max = cells.iter().map(|c| c.price).max().unwrap_or(0);
    let legend_end = ROW_HEADER + STEPS as f64 * (SWATCH + GAP);
    let width = (ROW_HEADER + returns.len() as f64 * CELL_W).max(legend_end + 52.0);
    let grid_bottom = COL_HEADER + departs.len() as f64 * CELL_H;
    let height = grid_bottom + LEGEND;

    let column_heads = returns
        .iter()
        .enumerate()
        .map(|(i, ret)| {
            let x = ROW_HEADER + CELL_W * (i as f64 + 0.5);
            view! { <text class="tick" x=fmt_coord(x) y="16" text-anchor="middle">{column_title(ret)}</text> }
        })
        .collect_view();

    let row_heads = departs
        .iter()
        .enumerate()
        .map(|(i, depart)| {
            let y = COL_HEADER + CELL_H * (i as f64 + 0.5) + 4.0;
            view! { <text class="tick" x=fmt_coord(ROW_HEADER - 8.0) y=fmt_coord(y) text-anchor="end">{short_date(depart)}</text> }
        })
        .collect_view();

    let squares = cells
        .iter()
        .map(|cell| {
            let col = returns.iter().position(|r| *r == cell.ret).unwrap_or(0);
            let row = departs.iter().position(|d| *d == cell.depart).unwrap_or(0);
            let x = ROW_HEADER + col as f64 * CELL_W;
            let y = COL_HEADER + row as f64 * CELL_H;
            let step = heat_step(cell.price, min, max, STEPS);
            view! {
                <g class="hit cell-hit">
                    <rect class=format!("cell heat-{step}") x=fmt_coord(x + GAP / 2.0) y=fmt_coord(y + GAP / 2.0) width=fmt_coord(CELL_W - GAP) height=fmt_coord(CELL_H - GAP) rx="4"></rect>
                    <text class=format!("cell-label ink-{step}") x=fmt_coord(x + CELL_W / 2.0) y=fmt_coord(y + CELL_H / 2.0 + 4.0) text-anchor="middle">{money(cell.price)}</text>
                    <title>{cell_title(cell)}</title>
                </g>
            }
        })
        .collect_view();

    let legend_y = grid_bottom + 12.0;
    let legend_x = ROW_HEADER;
    let swatches = (0..STEPS)
        .map(|step| {
            view! {
                <rect class=format!("swatch heat-{step}") x=fmt_coord(legend_x + step as f64 * (SWATCH + GAP)) y=fmt_coord(legend_y) width=fmt_coord(SWATCH) height="10" rx="2"></rect>
            }
        })
        .collect_view();

    view! {
        <figure class="chart grid-chart">
            <svg class="grid-svg" viewBox=format!("0 0 {width} {height}") width=fmt_coord(width * DISPLAY_SCALE) role="img" aria-label=label>
                {column_heads}
                {row_heads}
                {squares}
                <text class="tick" x=fmt_coord(legend_x - 6.0) y=fmt_coord(legend_y + 9.0) text-anchor="end">{money(min)}</text>
                {swatches}
                <text class="tick" x=fmt_coord(legend_end + 4.0) y=fmt_coord(legend_y + 9.0)>{money(max)}</text>
            </svg>
        </figure>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    fn cell(depart: &str, ret: Option<&str>, price: i64) -> GridCell {
        GridCell {
            depart: depart.into(),
            ret: ret.map(Into::into),
            price,
        }
    }

    #[test]
    fn colours_cells_from_cheapest_to_dearest() {
        let cells = vec![
            cell("2026-12-20", Some("2026-12-27"), 212),
            cell("2026-12-20", Some("2026-12-28"), 300),
            cell("2026-12-21", Some("2026-12-27"), 412),
        ];
        let html = view! { <DateGrid cells=cells label="Date grid".to_string() /> }.to_html();
        assert!(html.contains("<svg"), "{html}");
        assert!(html.contains("heat-0"), "{html}");
        assert!(html.contains("heat-2"), "{html}");
        assert!(html.contains("heat-4"), "{html}");
        assert!(
            html.contains("<title>12-20 → 12-27: $212</title>"),
            "{html}"
        );
        assert_eq!(html.matches("class=\"cell heat-").count(), 3, "{html}");
    }

    #[test]
    fn one_way_cells_share_a_single_column() {
        let cells = vec![cell("2026-12-20", None, 212), cell("2026-12-21", None, 250)];
        let html = view! { <DateGrid cells=cells label="Date grid".to_string() /> }.to_html();
        assert!(html.contains("one-way"), "{html}");
        assert!(html.contains("<title>12-21: $250</title>"), "{html}");
    }

    #[test]
    fn empty_grid_renders_an_empty_state() {
        let html = view! { <DateGrid cells=vec![] label="x".to_string() /> }.to_html();
        assert!(!html.contains("<svg"), "{html}");
    }
}
