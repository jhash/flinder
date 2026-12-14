use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use flinder_engine::Engine;

pub const MCP_PATH: &str = "/mcp";

const PROXY_HEADERS: [&str; 5] = [
    "forwarded",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-real-ip",
    "tailscale-user-login",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Granted,
    MissingToken,
    WrongToken,
    NotLoopback,
}

#[derive(Clone)]
struct McpToken(Option<Arc<str>>);

impl McpToken {
    fn new(token: Option<&str>) -> Self {
        let token = token.map(str::trim).filter(|token| !token.is_empty());
        Self(token.map(Arc::from))
    }
}

pub fn mcp_router(engine: Arc<Engine>, token: Option<&str>) -> Router {
    Router::new()
        .route_service(MCP_PATH, flinder_mcp::http_service(engine))
        .layer(middleware::from_fn_with_state(
            McpToken::new(token),
            require_access,
        ))
}

pub fn mcp_access(token: Option<&str>, authorization: Option<&str>, loopback: bool) -> Access {
    let Some(expected) = token else {
        return if loopback {
            Access::Granted
        } else {
            Access::NotLoopback
        };
    };
    match authorization.and_then(bearer_token) {
        None => Access::MissingToken,
        Some(given) if same_secret(given, expected) => Access::Granted,
        Some(_) => Access::WrongToken,
    }
}

fn bearer_token(authorization: &str) -> Option<&str> {
    let (scheme, token) = authorization.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

fn same_secret(given: &str, expected: &str) -> bool {
    let (given, expected) = (given.as_bytes(), expected.as_bytes());
    given.len() == expected.len()
        && given
            .iter()
            .zip(expected)
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

pub fn is_loopback(peer: Option<SocketAddr>, headers: &HeaderMap) -> bool {
    let peer_is_local = peer.is_some_and(|peer| peer.ip().is_loopback());
    let proxied = PROXY_HEADERS.iter().any(|name| headers.contains_key(*name));
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    peer_is_local && !proxied && host.is_some_and(host_is_loopback)
}

fn host_is_loopback(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.rsplit_once(':').map_or(host, |(name, _)| name),
    };
    name.eq_ignore_ascii_case("localhost")
        || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

async fn require_access(State(token): State<McpToken>, request: Request, next: Next) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let authorization = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    let loopback = is_loopback(peer, request.headers());
    match mcp_access(token.0.as_deref(), authorization, loopback) {
        Access::Granted => next.run(request).await,
        Access::MissingToken | Access::WrongToken => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer realm=\"flinder\"")],
            "flinder: send Authorization: Bearer <mcp_token>\n",
        )
            .into_response(),
        Access::NotLoopback => (
            StatusCode::FORBIDDEN,
            "flinder: /mcp is loopback only until mcp_token is set; run `flinder mcp-token`\n",
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use flinder_engine::Config;
    use flinder_engine::testing::FakeSource;
    use flinder_store::Store;
    use serde_json::{Value, json};

    use super::*;

    const TOKEN: &str = "s3cret-token";

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    fn local_peer() -> Option<SocketAddr> {
        Some(SocketAddr::from(([127, 0, 0, 1], 50000)))
    }

    #[test]
    fn matching_bearer_token_is_accepted() {
        let auth = format!("Bearer {TOKEN}");
        assert_eq!(mcp_access(Some(TOKEN), Some(&auth), false), Access::Granted);
        let lower = format!("bearer {TOKEN}");
        assert_eq!(mcp_access(Some(TOKEN), Some(&lower), true), Access::Granted);
    }

    #[test]
    fn missing_token_is_rejected_even_from_loopback() {
        assert_eq!(mcp_access(Some(TOKEN), None, true), Access::MissingToken);
        assert_eq!(
            mcp_access(Some(TOKEN), Some("Bearer "), false),
            Access::MissingToken
        );
        assert_eq!(
            mcp_access(Some(TOKEN), Some(TOKEN), false),
            Access::MissingToken
        );
    }

    #[test]
    fn wrong_token_is_rejected() {
        assert_eq!(
            mcp_access(Some(TOKEN), Some("Bearer nope"), true),
            Access::WrongToken
        );
        assert_eq!(
            mcp_access(Some(TOKEN), Some("Bearer s3cret-tokeN"), false),
            Access::WrongToken
        );
        assert_eq!(
            mcp_access(Some(TOKEN), Some("Basic s3cret-token"), false),
            Access::MissingToken
        );
    }

    #[test]
    fn without_a_token_only_loopback_is_allowed() {
        assert_eq!(mcp_access(None, None, true), Access::Granted);
        assert_eq!(mcp_access(None, None, false), Access::NotLoopback);
        assert_eq!(
            mcp_access(None, Some("Bearer anything"), false),
            Access::NotLoopback
        );
    }

    #[test]
    fn blank_configured_token_counts_as_unset() {
        assert!(McpToken::new(Some("  ")).0.is_none());
        assert_eq!(McpToken::new(Some(" abc ")).0.as_deref(), Some("abc"));
    }

    #[test]
    fn loopback_needs_a_local_peer_host_and_no_proxy_headers() {
        let local = headers(&[("host", "127.0.0.1:3210")]);
        assert!(is_loopback(local_peer(), &local));
        assert!(is_loopback(
            local_peer(),
            &headers(&[("host", "localhost")])
        ));
        assert!(is_loopback(
            local_peer(),
            &headers(&[("host", "[::1]:3210")])
        ));
        assert!(!is_loopback(None, &local));
        assert!(!is_loopback(
            Some(SocketAddr::from(([100, 64, 0, 7], 50000))),
            &local
        ));
        assert!(!is_loopback(
            local_peer(),
            &headers(&[("host", "flinder.example.ts.net")])
        ));
        assert!(!is_loopback(local_peer(), &HeaderMap::new()));
        for proxy in PROXY_HEADERS {
            let proxied = headers(&[("host", "127.0.0.1:3210"), (proxy, "100.64.0.7")]);
            assert!(!is_loopback(local_peer(), &proxied), "{proxy}");
        }
    }

    async fn spawn(token: Option<&str>) -> String {
        let store = Store::open_memory().await.unwrap();
        let engine = Arc::new(Engine::new(
            store,
            Arc::new(FakeSource::new()),
            None,
            Config::default(),
        ));
        let app = mcp_router(engine, token);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        format!("http://{addr}{MCP_PATH}")
    }

    async fn post(url: &str, body: Value, extra: &[(&str, &str)]) -> (u16, String) {
        let mut request = reqwest::Client::new()
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(body.to_string());
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.text().await.unwrap())
    }

    fn initialize() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }
        })
    }

    #[tokio::test]
    async fn http_initialize_and_tools_list_work_with_the_token() {
        let url = spawn(Some(TOKEN)).await;
        let auth = format!("Bearer {TOKEN}");
        let (status, body) = post(&url, initialize(), &[("authorization", &auth)]).await;
        assert_eq!(status, 200, "{body}");
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["result"]["serverInfo"]["name"], "flinder");
        assert!(
            reply["result"]["instructions"]
                .as_str()
                .unwrap()
                .contains("list_trips")
        );
        let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let (status, body) = post(
            &url,
            list,
            &[
                ("authorization", &auth),
                ("mcp-protocol-version", "2025-06-18"),
            ],
        )
        .await;
        assert_eq!(status, 200, "{body}");
        let reply: Value = serde_json::from_str(&body).unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "track_trip"));
        assert_eq!(tools.len(), 14);
    }

    #[tokio::test]
    async fn http_rejects_missing_and_wrong_tokens() {
        let url = spawn(Some(TOKEN)).await;
        let (status, _) = post(&url, initialize(), &[]).await;
        assert_eq!(status, 401);
        let (status, _) = post(&url, initialize(), &[("authorization", "Bearer wrong")]).await;
        assert_eq!(status, 401);
    }

    #[tokio::test]
    async fn http_without_a_token_serves_loopback_but_not_proxied_requests() {
        let url = spawn(None).await;
        let (status, body) = post(&url, initialize(), &[]).await;
        assert_eq!(status, 200, "{body}");
        let (status, _) = post(&url, initialize(), &[("x-forwarded-for", "100.64.0.7")]).await;
        assert_eq!(status, 403);
    }
}
