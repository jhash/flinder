use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use flinder_core::dates::pair_text;
use flinder_core::{DatePair, Passengers, PriceLevel, Ranked, RankedTrip};
use flinder_engine::{Config, Engine};
use leptos::prelude::*;
use leptos_axum::{LeptosRoutes, generate_route_list};

use crate::app::{App, shell};
use crate::chat::{ChatHub, new_chat_hub};
use crate::jobs::SearchHub;
use crate::mcp_http::{MCP_PATH, mcp_router};
use crate::pages::{LegRow, Level, OptionRow, TripRow};

const CHECKOUT_SITE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/site");
const INSTALLED_SITE_DIR: &str = "site";
const OUTPUT_NAME: &str = "flinder";

pub async fn serve(engine: Arc<Engine>, port: u16) -> anyhow::Result<()> {
    let options = leptos_options(port);
    let allowed = Arc::new(AllowedOrigins::new(port, engine.config.web_url.as_deref()));
    let addr = options.site_addr;
    let mcp = mcp_router(engine.clone(), engine.config.mcp_token.as_deref());
    let routes = generate_route_list(App);
    let hub = Arc::new(SearchHub::new());
    tokio::spawn(hub.clone().sweep_forever());
    let chats = Arc::new(new_chat_hub());
    tokio::spawn(chats.clone().sweep_forever());
    let context = move || {
        provide_context(engine.clone());
        provide_context(hub.clone());
        provide_context(chats.clone());
    };
    let app = Router::new()
        .leptos_routes_with_context(&options, routes, context, {
            let options = options.clone();
            move || shell(options.clone())
        })
        .fallback(leptos_axum::file_and_error_handler(shell))
        .with_state(options)
        .merge(mcp)
        .layer(middleware::from_fn_with_state(allowed, local_only));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("flinder web on http://{addr} (MCP at {MCP_PATH})");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

pub fn installed_site_root() -> PathBuf {
    Config::home_dir().join(INSTALLED_SITE_DIR)
}

fn resolve_site_root(env_root: Option<String>, installed: &Path, checkout: &str) -> String {
    if let Some(root) = env_root {
        return root;
    }
    if installed.is_dir() {
        return installed.display().to_string();
    }
    checkout.to_string()
}

fn leptos_options(port: u16) -> LeptosOptions {
    let env_or = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.into());
    LeptosOptions::builder()
        .output_name(env_or("LEPTOS_OUTPUT_NAME", OUTPUT_NAME))
        .site_root(resolve_site_root(
            std::env::var("LEPTOS_SITE_ROOT").ok(),
            &installed_site_root(),
            CHECKOUT_SITE_ROOT,
        ))
        .site_pkg_dir(env_or("LEPTOS_SITE_PKG_DIR", "pkg"))
        .site_addr(SocketAddr::from(([127, 0, 0, 1], port)))
        .build()
}

pub fn engine() -> Result<Arc<Engine>, ServerFnError> {
    use_context::<Arc<Engine>>()
        .ok_or_else(|| ServerFnError::new("flinder engine is not available"))
}

pub fn hub() -> Result<Arc<SearchHub>, ServerFnError> {
    use_context::<Arc<SearchHub>>()
        .ok_or_else(|| ServerFnError::new("flinder search hub is not available"))
}

pub fn chat_hub() -> Result<Arc<ChatHub>, ServerFnError> {
    use_context::<Arc<ChatHub>>()
        .ok_or_else(|| ServerFnError::new("flinder chat hub is not available"))
}

pub fn fail(error: anyhow::Error) -> ServerFnError {
    ServerFnError::new(format!("{error:#}"))
}

pub fn level(level: Option<PriceLevel>) -> Option<Level> {
    level.map(|l| match l {
        PriceLevel::Low => Level::Low,
        PriceLevel::Typical => Level::Typical,
        PriceLevel::High => Level::High,
    })
}

pub fn option_row(dates: String, ranked: &Ranked, party: &Passengers) -> OptionRow {
    let itinerary = &ranked.itinerary;
    let cost = &ranked.cost;
    OptionRow {
        dates,
        airline: itinerary.airline_text(),
        route: itinerary.route_text(),
        times: itinerary.times_text(),
        stops: itinerary.stops(),
        price: cost.price,
        per_person: party.per_person(cost.price),
        time_cost: cost.time_cost,
        stop_cost: cost.stop_cost,
        airport_cost: cost.airport_cost,
        red_eye_cost: cost.red_eye_cost,
        airline_bonus: cost.airline_bonus,
        late_cost: cost.late_cost,
        effective: cost.effective,
        notes: cost.notes.clone(),
        link: itinerary.link().map(str::to_string),
        bookable: itinerary.booking_url.is_some(),
    }
}

fn leg_row(label: &str, itinerary: &flinder_core::Itinerary) -> LegRow {
    LegRow {
        label: label.to_string(),
        airline: itinerary.airline_text(),
        flights: itinerary.flight_numbers_text(),
        route: itinerary.route_text(),
        times: itinerary.times_text(),
        stops: itinerary.stops(),
    }
}

fn breakdown_text(cost: &flinder_core::CostBreakdown) -> String {
    let parts: Vec<String> = cost
        .adjustments()
        .into_iter()
        .map(|(name, amount)| {
            let sign = if amount > 0 { "+" } else { "-" };
            format!("{name} {sign}${}", amount.abs())
        })
        .collect();
    if parts.is_empty() {
        "no adjustments".to_string()
    } else {
        parts.join(" · ")
    }
}

pub fn trip_row(ranked: &RankedTrip, party: &Passengers) -> TripRow {
    let trip = &ranked.trip;
    let mut legs = vec![leg_row("Out", &trip.outbound)];
    legs.extend(trip.ret.iter().map(|ret| leg_row("Return", ret)));
    TripRow {
        dates: pair_text(&trip.dates),
        legs,
        price: ranked.cost.price,
        price_label: party.total_label(),
        per_person: party.per_person(ranked.cost.price),
        effective: ranked.cost.effective,
        reason: ranked.cost.reason(),
        breakdown: breakdown_text(&ranked.cost),
        notes: ranked.cost.notes.clone(),
        link: (!trip.booking_url.is_empty()).then(|| trip.booking_url.clone()),
        bookable: trip.is_complete(),
    }
}

pub fn outbound_pick(dates: &DatePair, ranked: &Ranked, party: &Passengers) -> TripRow {
    let itinerary = &ranked.itinerary;
    TripRow {
        dates: pair_text(dates),
        legs: vec![leg_row("Out", itinerary)],
        price: ranked.cost.price,
        price_label: party.total_label(),
        per_person: party.per_person(ranked.cost.price),
        effective: ranked.cost.effective,
        reason: ranked.cost.reason(),
        breakdown: breakdown_text(&ranked.cost),
        notes: ranked.cost.notes.clone(),
        link: itinerary.link().map(str::to_string),
        bookable: itinerary.booking_url.is_some(),
    }
}

pub fn optional(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

#[derive(Debug, Clone)]
pub struct AllowedOrigins(Vec<String>);

impl AllowedOrigins {
    pub fn new(port: u16, web_url: Option<&str>) -> Self {
        let mut origins = vec![
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
        ];
        origins.extend(web_url.and_then(origin_of));
        Self(origins)
    }

    fn allows_host(&self, host: &str) -> bool {
        self.0
            .iter()
            .any(|origin| origin_host(origin).eq_ignore_ascii_case(host))
    }

    fn allows_origin(&self, origin: &str) -> bool {
        self.0
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(origin))
    }
}

fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty()).then(|| format!("{scheme}://{authority}"))
}

fn origin_host(origin: &str) -> &str {
    origin.split_once("://").map_or(origin, |(_, host)| host)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FetchMetadata<'a> {
    pub site: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub dest: Option<&'a str>,
}

impl FetchMetadata<'_> {
    fn comes_from_another_site(&self) -> bool {
        matches!(self.site, Some("cross-site" | "same-site"))
    }

    fn is_top_level_navigation(&self, method: &Method) -> bool {
        let reads = method == Method::GET || method == Method::HEAD;
        reads && self.mode == Some("navigate") && self.dest.is_none_or(|dest| dest == "document")
    }
}

pub fn allowed_request(
    method: &Method,
    host: Option<&str>,
    origin: Option<&str>,
    fetch: FetchMetadata,
    allowed: &AllowedOrigins,
) -> bool {
    if !host.is_some_and(|host| allowed.allows_host(host)) {
        return false;
    }
    if fetch.comes_from_another_site() && !fetch.is_top_level_navigation(method) {
        return false;
    }
    if method == Method::GET || method == Method::HEAD {
        return true;
    }
    origin.is_none_or(|origin| allowed.allows_origin(origin))
}

async fn local_only(
    State(allowed): State<Arc<AllowedOrigins>>,
    request: Request,
    next: Next,
) -> Response {
    if !request_allowed(&request, &allowed) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

fn request_allowed(request: &Request, allowed: &AllowedOrigins) -> bool {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    allowed_request(
        request.method(),
        header(header::HOST.as_str()),
        header(header::ORIGIN.as_str()),
        FetchMetadata {
            site: header("sec-fetch-site"),
            mode: header("sec-fetch-mode"),
            dest: header("sec-fetch-dest"),
        },
        allowed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> AllowedOrigins {
        AllowedOrigins::new(3210, None)
    }

    fn tailnet() -> AllowedOrigins {
        AllowedOrigins::new(3210, Some("https://flinder.example.ts.net:8447/"))
    }

    #[test]
    fn output_name_is_baked_in_at_compile_time() {
        assert_eq!(option_env!("LEPTOS_OUTPUT_NAME"), Some(OUTPUT_NAME));
    }

    #[test]
    fn env_root_wins_over_installed_and_checkout() {
        let installed = std::env::temp_dir();
        let root = resolve_site_root(Some("/env/site".into()), &installed, "/checkout/site");
        assert_eq!(root, "/env/site");
    }

    #[test]
    fn installed_root_wins_over_checkout_when_present() {
        let installed = std::env::temp_dir();
        let root = resolve_site_root(None, &installed, "/checkout/site");
        assert_eq!(root, installed.display().to_string());
    }

    #[test]
    fn checkout_root_is_the_last_resort() {
        let missing = std::env::temp_dir().join("flinder-no-such-site-dir");
        let root = resolve_site_root(None, &missing, "/checkout/site");
        assert_eq!(root, "/checkout/site");
    }

    const LOCAL_HOST: Option<&str> = Some("127.0.0.1:3210");
    const NO_FETCH: FetchMetadata<'static> = FetchMetadata {
        site: None,
        mode: None,
        dest: None,
    };

    fn fetch<'a>(site: &'a str, mode: &'a str, dest: &'a str) -> FetchMetadata<'a> {
        FetchMetadata {
            site: Some(site),
            mode: Some(mode),
            dest: Some(dest),
        }
    }

    fn site(site: Option<&str>) -> FetchMetadata<'_> {
        FetchMetadata { site, ..NO_FETCH }
    }

    #[test]
    fn local_hosts_may_read_and_write() {
        assert!(allowed_request(
            &Method::GET,
            LOCAL_HOST,
            None,
            NO_FETCH,
            &local()
        ));
        assert!(allowed_request(
            &Method::GET,
            Some("localhost:3210"),
            None,
            NO_FETCH,
            &local()
        ));
        assert!(allowed_request(
            &Method::POST,
            LOCAL_HOST,
            Some("http://127.0.0.1:3210"),
            NO_FETCH,
            &local()
        ));
        assert!(allowed_request(
            &Method::POST,
            LOCAL_HOST,
            None,
            NO_FETCH,
            &local()
        ));
    }

    #[test]
    fn foreign_hosts_are_rejected_to_stop_dns_rebinding() {
        assert!(!allowed_request(
            &Method::GET,
            Some("evil.example:3210"),
            None,
            NO_FETCH,
            &local()
        ));
        assert!(!allowed_request(
            &Method::GET,
            None,
            None,
            NO_FETCH,
            &local()
        ));
        assert!(!allowed_request(
            &Method::GET,
            Some("127.0.0.1:9999"),
            None,
            NO_FETCH,
            &local()
        ));
    }

    #[test]
    fn foreign_hosts_are_rejected_even_for_navigation() {
        let navigation = fetch("cross-site", "navigate", "document");
        for host in [Some("evil.example:3210"), Some("127.0.0.1:9999"), None] {
            assert!(
                !allowed_request(&Method::GET, host, None, navigation, &local()),
                "{host:?}"
            );
        }
    }

    #[test]
    fn links_from_other_sites_may_open_pages() {
        for from in ["same-site", "cross-site"] {
            for method in [Method::GET, Method::HEAD] {
                assert!(
                    allowed_request(
                        &method,
                        LOCAL_HOST,
                        None,
                        fetch(from, "navigate", "document"),
                        &local()
                    ),
                    "{method} {from}"
                );
            }
            let without_dest = FetchMetadata {
                site: Some(from),
                mode: Some("navigate"),
                dest: None,
            };
            assert!(allowed_request(
                &Method::GET,
                LOCAL_HOST,
                None,
                without_dest,
                &local()
            ));
        }
    }

    #[test]
    fn other_sites_may_not_frame_fetch_or_embed_pages() {
        for from in ["same-site", "cross-site"] {
            for (mode, dest) in [
                ("cors", "empty"),
                ("no-cors", "script"),
                ("same-origin", "empty"),
                ("navigate", "iframe"),
            ] {
                assert!(
                    !allowed_request(
                        &Method::GET,
                        LOCAL_HOST,
                        None,
                        fetch(from, mode, dest),
                        &local()
                    ),
                    "{from} {mode} {dest}"
                );
            }
        }
    }

    #[test]
    fn cross_site_and_same_site_requests_without_navigation_are_rejected() {
        for method in [Method::GET, Method::HEAD, Method::POST] {
            for from in ["cross-site", "same-site"] {
                assert!(
                    !allowed_request(&method, LOCAL_HOST, None, site(Some(from)), &local()),
                    "{method} {from}"
                );
            }
            for from in [Some("same-origin"), Some("none"), None] {
                assert!(
                    allowed_request(&method, LOCAL_HOST, None, site(from), &local()),
                    "{method} {from:?}"
                );
            }
        }
    }

    #[test]
    fn cross_site_posts_are_rejected() {
        assert!(!allowed_request(
            &Method::POST,
            LOCAL_HOST,
            Some("https://evil.example"),
            NO_FETCH,
            &local()
        ));
        assert!(!allowed_request(
            &Method::POST,
            LOCAL_HOST,
            Some("null"),
            NO_FETCH,
            &local()
        ));
        for from in ["cross-site", "same-site"] {
            assert!(
                !allowed_request(
                    &Method::POST,
                    LOCAL_HOST,
                    Some("https://evil.example"),
                    fetch(from, "navigate", "document"),
                    &local()
                ),
                "{from}"
            );
        }
    }

    #[test]
    fn the_web_url_host_may_read_and_write() {
        let host = Some("flinder.example.ts.net:8447");
        assert!(allowed_request(
            &Method::GET,
            host,
            None,
            NO_FETCH,
            &tailnet()
        ));
        assert!(allowed_request(
            &Method::POST,
            host,
            Some("https://flinder.example.ts.net:8447"),
            site(Some("same-origin")),
            &tailnet()
        ));
        assert!(allowed_request(
            &Method::GET,
            LOCAL_HOST,
            None,
            NO_FETCH,
            &tailnet()
        ));
        assert!(allowed_request(
            &Method::GET,
            host,
            None,
            fetch("same-site", "navigate", "document"),
            &tailnet()
        ));
    }

    #[test]
    fn the_web_url_host_is_only_allowed_when_configured() {
        let host = Some("flinder.example.ts.net:8447");
        assert!(!allowed_request(
            &Method::GET,
            host,
            None,
            NO_FETCH,
            &local()
        ));
        for other in [
            "flinder.example.ts.net",
            "evil.example:8447",
            "example.ts.net:8447",
        ] {
            assert!(
                !allowed_request(&Method::GET, Some(other), None, NO_FETCH, &tailnet()),
                "{other}"
            );
        }
    }

    #[test]
    fn cross_origin_posts_to_the_web_url_host_are_rejected() {
        let host = Some("flinder.example.ts.net:8447");
        for origin in [
            "https://evil.example",
            "http://flinder.example.ts.net:8447",
            "https://flinder.example.ts.net",
            "null",
        ] {
            assert!(
                !allowed_request(&Method::POST, host, Some(origin), NO_FETCH, &tailnet()),
                "{origin}"
            );
        }
    }

    #[test]
    fn web_url_origin_drops_any_path() {
        assert_eq!(
            origin_of("https://flinder.example.ts.net:8447/trips/1?x=1"),
            Some("https://flinder.example.ts.net:8447".into())
        );
        assert_eq!(origin_of("flinder.example.ts.net"), None);
        assert_eq!(origin_of("https://"), None);
    }
}
