use leptos::prelude::*;

use super::{fmt_coord, money, money_f64, nice_ticks, scale};

const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 210.0;
const LEFT: f64 = 52.0;
const RIGHT: f64 = 16.0;
const TOP: f64 = 24.0;
const BOTTOM: f64 = 30.0;
const MAX_BAR: f64 = 24.0;
const RADIUS: f64 = 4.0;

fn column_path(x: f64, width: f64, top: f64, baseline: f64) -> String {
    let r = RADIUS.min(baseline - top).min(width / 2.0).max(0.0);
    let right = x + width;
    [
        format!("M{},{}", fmt_coord(x), fmt_coord(baseline)),
        format!("V{}", fmt_coord(top + r)),
        format!(
            "Q{},{} {},{}",
            fmt_coord(x),
            fmt_coord(top),
            fmt_coord(x + r),
            fmt_coord(top)
        ),
        format!("H{}", fmt_coord(right - r)),
        format!(
            "Q{},{} {},{}",
            fmt_coord(right),
            fmt_coord(top),
            fmt_coord(right),
            fmt_coord(top + r)
        ),
        format!("V{}", fmt_coord(baseline)),
        "Z".to_string(),
    ]
    .join(" ")
}

fn bar_class(index: usize, highlight: Option<usize>) -> &'static str {
    match highlight {
        None => "bar",
        Some(best) if best == index => "bar highlight",
        Some(_) => "bar muted",
    }
}

#[component]
pub fn BarChart(
    bars: Vec<(String, i64)>,
    highlight: Option<usize>,
    label: String,
) -> impl IntoView {
    if bars.is_empty() {
        return view! { <p class="empty">"Not enough data yet."</p> }.into_any();
    }
    let max = bars.iter().map(|b| b.1).max().unwrap_or(0).max(1) as f64;
    let ticks = nice_ticks(0.0, max, 4);
    let domain = (0.0, ticks[ticks.len() - 1]);
    let baseline = HEIGHT - BOTTOM;
    let y = |v: f64| scale(v, domain, (baseline, TOP));
    let slot = (WIDTH - LEFT - RIGHT) / bars.len() as f64;
    let bar_width = MAX_BAR.min(slot * 0.6);

    let gridlines = ticks
        .iter()
        .map(|t| {
            let ty = fmt_coord(y(*t));
            view! {
                <line class="gridline" x1=fmt_coord(LEFT) x2=fmt_coord(WIDTH - RIGHT) y1=ty.clone() y2=ty></line>
                <text class="tick" x=fmt_coord(LEFT - 8.0) y=fmt_coord(y(*t) + 4.0) text-anchor="end">{money_f64(*t)}</text>
            }
        })
        .collect_view();

    let columns = bars
        .iter()
        .enumerate()
        .map(|(i, (name, value))| {
            let centre = LEFT + slot * (i as f64 + 0.5);
            let top = y(*value as f64);
            let path = column_path(centre - bar_width / 2.0, bar_width, top, baseline);
            let cap = (highlight == Some(i)).then(|| {
                view! {
                    <text class="value-label" x=fmt_coord(centre) y=fmt_coord(top - 6.0) text-anchor="middle">{money(*value)}</text>
                }
            });
            let tip = format!("{name}: {}", money(*value));
            view! {
                <g class="hit bar-hit">
                    <rect class="hit-area" x=fmt_coord(centre - slot / 2.0) y=fmt_coord(TOP) width=fmt_coord(slot) height=fmt_coord(baseline - TOP)></rect>
                    <path class=bar_class(i, highlight) d=path></path>
                    {cap}
                    <text class="tick" x=fmt_coord(centre) y=fmt_coord(HEIGHT - 10.0) text-anchor="middle">{name.clone()}</text>
                    <title>{tip}</title>
                </g>
            }
        })
        .collect_view();

    let rows = bars
        .iter()
        .map(|(name, value)| view! { <tr><td>{name.clone()}</td><td class="num">{money(*value)}</td></tr> })
        .collect_view();

    view! {
        <figure class="chart">
            <svg class="chart-svg" viewBox=format!("0 0 {WIDTH} {HEIGHT}") role="img" aria-label=label.clone()>
                {gridlines}
                <line class="axis" x1=fmt_coord(LEFT) x2=fmt_coord(WIDTH - RIGHT) y1=fmt_coord(baseline) y2=fmt_coord(baseline)></line>
                {columns}
            </svg>
            <details class="table-view">
                <summary>"Show table"</summary>
                <table>
                    <caption class="sr-only">{label}</caption>
                    <tbody>{rows}</tbody>
                </table>
            </details>
        </figure>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    fn bars() -> Vec<(String, i64)> {
        vec![
            ("Mon".into(), 320),
            ("Tue".into(), 250),
            ("Wed".into(), 280),
        ]
    }

    #[test]
    fn renders_one_bar_per_value_with_the_best_highlighted() {
        let html =
            view! { <BarChart bars=bars() highlight=Some(1) label="By weekday".to_string() /> }
                .to_html();
        assert_eq!(html.matches("class=\"bar").count(), 3, "{html}");
        assert_eq!(html.matches("bar highlight").count(), 1, "{html}");
        assert!(html.contains("<title>Tue: $250</title>"), "{html}");
        assert!(html.contains(">$250</text>"), "{html}");
    }

    #[test]
    fn no_highlight_means_no_emphasis() {
        let html = view! { <BarChart bars=bars() highlight=None label="By weekday".to_string() /> }
            .to_html();
        assert!(!html.contains("highlight"), "{html}");
    }

    #[test]
    fn empty_bars_render_an_empty_state() {
        let html =
            view! { <BarChart bars=vec![] highlight=None label="x".to_string() /> }.to_html();
        assert!(!html.contains("<svg"), "{html}");
    }
}
