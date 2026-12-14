use leptos::prelude::*;

use super::{fmt_coord, nice_ticks, scale};

const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 210.0;
const LEFT: f64 = 52.0;
const RIGHT: f64 = 16.0;
const TOP: f64 = 14.0;
const BOTTOM: f64 = 30.0;

struct Frame {
    x_domain: (f64, f64),
    y_domain: (f64, f64),
    ticks: Vec<f64>,
}

impl Frame {
    fn new(points: &[(f64, f64)], band: Option<(f64, f64)>) -> Self {
        let xs = points.iter().map(|p| p.0);
        let ys = points
            .iter()
            .map(|p| p.1)
            .chain(band.into_iter().flat_map(|(low, high)| [low, high]));
        let (x_min, x_max) = min_max(xs);
        let (y_min, y_max) = min_max(ys);
        let ticks = nice_ticks(y_min, y_max, 4);
        let y_domain = (ticks[0], ticks[ticks.len() - 1]);
        Self {
            x_domain: (x_min, x_max),
            y_domain,
            ticks,
        }
    }

    fn x(&self, v: f64) -> f64 {
        scale(v, self.x_domain, (LEFT, WIDTH - RIGHT))
    }

    fn y(&self, v: f64) -> f64 {
        scale(v, self.y_domain, (HEIGHT - BOTTOM, TOP))
    }
}

fn min_max(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

fn axis_label_indexes(count: usize) -> Vec<usize> {
    match count {
        0 => vec![],
        1 => vec![0],
        2 => vec![0, 1],
        n => vec![0, n / 2, n - 1],
    }
}

fn anchor_for(x: f64) -> &'static str {
    let plot_width = WIDTH - LEFT - RIGHT;
    if x - LEFT < plot_width * 0.15 {
        "start"
    } else if WIDTH - RIGHT - x < plot_width * 0.15 {
        "end"
    } else {
        "middle"
    }
}

#[component]
pub fn LineChart(
    points: Vec<(f64, f64)>,
    band: Option<(f64, f64)>,
    x_labels: Vec<String>,
    y_fmt: fn(f64) -> String,
    label: String,
) -> impl IntoView {
    if points.is_empty() {
        return view! { <p class="empty">"Not enough data yet."</p> }.into_any();
    }
    let frame = Frame::new(&points, band);
    let plot_bottom = HEIGHT - BOTTOM;
    let label_at = |i: usize| x_labels.get(i).cloned().unwrap_or_default();

    let gridlines = frame
        .ticks
        .iter()
        .map(|t| {
            let y = fmt_coord(frame.y(*t));
            view! {
                <line class="gridline" x1=fmt_coord(LEFT) x2=fmt_coord(WIDTH - RIGHT) y1=y.clone() y2=y.clone()></line>
                <text class="tick" x=fmt_coord(LEFT - 8.0) y=fmt_coord(frame.y(*t) + 4.0) text-anchor="end">{y_fmt(*t)}</text>
            }
        })
        .collect_view();

    let band_rect = band.map(|(low, high)| {
        let top = frame.y(high);
        let height = (frame.y(low) - top).max(1.0);
        view! {
            <rect class="band" x=fmt_coord(LEFT) y=fmt_coord(top) width=fmt_coord(WIDTH - LEFT - RIGHT) height=fmt_coord(height)></rect>
        }
    });

    let x_axis = axis_label_indexes(points.len())
        .into_iter()
        .map(|i| {
            let x = frame.x(points[i].0);
            view! {
                <text class="tick" x=fmt_coord(x) y=fmt_coord(HEIGHT - 10.0) text-anchor=anchor_for(x)>
                    {label_at(i)}
                </text>
            }
        })
        .collect_view();

    let polyline: String = points
        .iter()
        .map(|(x, y)| format!("{},{}", fmt_coord(frame.x(*x)), fmt_coord(frame.y(*y))))
        .collect::<Vec<_>>()
        .join(" ");

    let (last_x, last_y) = points[points.len() - 1];
    let end_x = frame.x(last_x);
    let end_y = frame.y(last_y);

    let column = if points.len() > 1 {
        (WIDTH - LEFT - RIGHT) / (points.len() - 1) as f64
    } else {
        WIDTH - LEFT - RIGHT
    };
    let hits = points
        .iter()
        .enumerate()
        .map(|(i, (x, y))| {
            let cx = frame.x(*x);
            let cy = frame.y(*y);
            let tip = format!("{}: {}", label_at(i), y_fmt(*y));
            let hit_left = (cx - column / 2.0).max(LEFT);
            let hit_right = (cx + column / 2.0).min(WIDTH - RIGHT);
            view! {
                <g class="hit">
                    <rect class="hit-area" x=fmt_coord(hit_left) y=fmt_coord(TOP) width=fmt_coord(hit_right - hit_left) height=fmt_coord(plot_bottom - TOP)></rect>
                    <line class="crosshair" x1=fmt_coord(cx) x2=fmt_coord(cx) y1=fmt_coord(TOP) y2=fmt_coord(plot_bottom)></line>
                    <circle class="hover-dot" cx=fmt_coord(cx) cy=fmt_coord(cy) r="4"></circle>
                    <title>{tip}</title>
                </g>
            }
        })
        .collect_view();

    let rows = points
        .iter()
        .enumerate()
        .map(
            |(i, (_, y))| view! { <tr><td>{label_at(i)}</td><td class="num">{y_fmt(*y)}</td></tr> },
        )
        .collect_view();

    view! {
        <figure class="chart">
            <svg class="chart-svg" viewBox=format!("0 0 {WIDTH} {HEIGHT}") role="img" aria-label=label.clone()>
                {gridlines}
                {band_rect}
                <line class="axis" x1=fmt_coord(LEFT) x2=fmt_coord(WIDTH - RIGHT) y1=fmt_coord(plot_bottom) y2=fmt_coord(plot_bottom)></line>
                {x_axis}
                <polyline class="line" points=polyline></polyline>
                <circle class="dot" cx=fmt_coord(end_x) cy=fmt_coord(end_y) r="4"></circle>
                <text class="end-label" x=fmt_coord(end_x - 6.0) y=fmt_coord(end_y - 10.0) text-anchor="end">{y_fmt(last_y)}</text>
                {hits}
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

#[component]
pub fn Sparkline(values: Vec<i64>) -> impl IntoView {
    const W: f64 = 96.0;
    const H: f64 = 28.0;
    const PAD: f64 = 4.0;
    if values.len() < 2 {
        return view! { <span class="spark-empty">"–"</span> }.into_any();
    }
    let (lo, hi) = min_max(values.iter().map(|v| *v as f64));
    let last = values.len() - 1;
    let at = |i: usize, v: i64| {
        (
            scale(i as f64, (0.0, last as f64), (PAD, W - PAD)),
            scale(v as f64, (lo, hi), (H - PAD, PAD)),
        )
    };
    let points: String = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let (x, y) = at(i, *v);
            format!("{},{}", fmt_coord(x), fmt_coord(y))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let (end_x, end_y) = at(last, values[last]);
    view! {
        <svg class="spark" viewBox=format!("0 0 {W} {H}") width=W height=H aria-hidden="true">
            <polyline class="spark-line" points=points></polyline>
            <circle class="spark-dot" cx=fmt_coord(end_x) cy=fmt_coord(end_y) r="3"></circle>
        </svg>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    fn dollars(v: f64) -> String {
        format!("${v:.0}")
    }

    fn render(band: Option<(f64, f64)>) -> String {
        let points = vec![(0.0, 320.0), (1.0, 280.0), (2.0, 300.0)];
        let labels = vec!["Oct 1".into(), "Oct 2".into(), "Oct 3".into()];
        view! {
            <LineChart
                points=points
                band=band
                x_labels=labels
                y_fmt=dollars
                label="Price over time".to_string()
            />
        }
        .to_html()
    }

    #[test]
    fn renders_polyline_and_band_rect() {
        let html = render(Some((250.0, 310.0)));
        assert!(html.contains("<svg"), "{html}");
        assert!(html.contains("<polyline"), "{html}");
        assert!(html.contains("class=\"band\"></rect>"), "{html}");
        assert!(html.contains("$300"), "{html}");
    }

    #[test]
    fn omits_band_when_absent() {
        let html = render(None);
        assert!(html.contains("<polyline"), "{html}");
        assert!(!html.contains("class=\"band\""), "{html}");
    }

    #[test]
    fn empty_points_render_an_empty_state() {
        let html = view! {
            <LineChart points=vec![] band=None x_labels=vec![] y_fmt=dollars label="x".to_string() />
        }
        .to_html();
        assert!(!html.contains("<svg"), "{html}");
        assert!(html.contains("Not enough data yet."), "{html}");
    }

    #[test]
    fn sparkline_marks_the_latest_point() {
        let html = view! { <Sparkline values=vec![300, 280, 260] /> }.to_html();
        assert!(html.contains("spark-line"), "{html}");
        assert!(html.contains("spark-dot"), "{html}");
    }

    #[test]
    fn every_point_has_a_tooltip_title() {
        let html = render(None);
        assert!(html.contains("<title>Oct 2: $280</title>"), "{html}");
    }
}
