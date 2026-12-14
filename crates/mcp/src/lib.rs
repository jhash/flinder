mod tools;

use std::sync::Arc;

use flinder_engine::Engine;
use rmcp::ServiceExt;
use rmcp::transport::stdio;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

pub use tools::FlinderServer;

pub type HttpService = StreamableHttpService<FlinderServer, NeverSessionManager>;

pub async fn serve_stdio(engine: Arc<Engine>) -> anyhow::Result<()> {
    let service = FlinderServer::new(engine).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

pub fn http_service(engine: Arc<Engine>) -> HttpService {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .disable_allowed_hosts();
    StreamableHttpService::new(
        move || Ok(FlinderServer::new(engine.clone())),
        Arc::new(NeverSessionManager::default()),
        config,
    )
}
