use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use flinder_core::SourceError;
use rand::Rng;
use tokio::sync::Mutex;
use tokio::time::Instant;

const MIN_INTERVAL: Duration = Duration::from_secs(2);
const MAX_JITTER_MS: u64 = 1000;
const RETRY_DELAY: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const BOT_CHECK_PATHS: [&str; 2] = ["/sgsync", "/sorry/"];

pub struct Page {
    pub status: reqwest::StatusCode,
    pub location: Option<String>,
    pub cookies: Vec<String>,
    pub body: String,
}

fn is_bot_check(url: &reqwest::Url) -> bool {
    BOT_CHECK_PATHS
        .iter()
        .any(|path| url.path().starts_with(path))
}

fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if is_bot_check(attempt.url()) || attempt.previous().len() >= 10 {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

async fn into_page(resp: reqwest::Response) -> Result<Page, SourceError> {
    let headers = resp.headers();
    let location = headers
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let cookies = headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .map(|pair| pair.trim().to_string())
        .collect();
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| SourceError::Http(e.to_string()))?;
    Ok(Page {
        status,
        location,
        cookies,
        body,
    })
}

#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    last_request: Arc<Mutex<HashMap<String, Instant>>>,
}

impl HttpClient {
    pub fn new() -> Result<Self, SourceError> {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .gzip(true)
            .redirect(redirect_policy())
            .build()
            .map_err(|e| SourceError::Http(e.to_string()))?;
        Ok(Self {
            client,
            last_request: Arc::default(),
        })
    }

    async fn wait_turn(&self, host: &str) {
        let jitter = Duration::from_millis(rand::rng().random_range(0..=MAX_JITTER_MS));
        let slot = {
            let mut last = self.last_request.lock().await;
            let now = Instant::now();
            let slot = last
                .get(host)
                .map_or(now, |prev| (*prev + MIN_INTERVAL + jitter).max(now));
            last.insert(host.to_string(), slot);
            slot
        };
        tokio::time::sleep_until(slot).await;
    }

    async fn attempt(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<reqwest::Response, reqwest::Error> {
        let mut req = self.client.get(url);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        req.send().await
    }

    pub async fn get_page(&self, url: &str, headers: &[(&str, &str)]) -> Result<Page, SourceError> {
        let host = reqwest::Url::parse(url)
            .map_err(|e| SourceError::Http(e.to_string()))?
            .host_str()
            .unwrap_or_default()
            .to_string();
        let mut retried = false;
        loop {
            self.wait_turn(&host).await;
            tracing::debug!(%host, "http get");
            let outcome = self.attempt(url, headers).await;
            let retryable = match &outcome {
                Ok(resp) => resp.status().is_server_error(),
                Err(e) => e.is_timeout(),
            };
            if retryable && !retried {
                retried = true;
                tokio::time::sleep(RETRY_DELAY).await;
                continue;
            }
            let resp = outcome.map_err(|e| SourceError::Http(e.to_string()))?;
            return into_page(resp).await;
        }
    }

    pub async fn get_text(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<String, SourceError> {
        let page = self.get_page(url, headers).await?;
        if !page.status.is_success() {
            return Err(SourceError::Http(format!("status {}", page.status)));
        }
        Ok(page.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_google_bot_check_paths() {
        let check = |u: &str| is_bot_check(&reqwest::Url::parse(u).unwrap());
        assert!(check("https://www.google.com/sgsync?url=x&sig=y"));
        assert!(check("https://www.google.com/sorry/index?continue=x"));
        assert!(!check("https://www.google.com/travel/flights?tfs=x"));
    }

    #[tokio::test(start_paused = true)]
    async fn same_host_requests_are_spaced() {
        let http = HttpClient::new().unwrap();
        http.wait_turn("a.example").await;
        let first = Instant::now();
        http.wait_turn("a.example").await;
        assert!(Instant::now() - first >= MIN_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn different_hosts_do_not_block_each_other() {
        let http = HttpClient::new().unwrap();
        http.wait_turn("a.example").await;
        let queued = http.clone();
        let blocked = tokio::spawn(async move { queued.wait_turn("a.example").await });
        tokio::task::yield_now().await;
        let before = Instant::now();
        http.wait_turn("b.example").await;
        assert_eq!(Instant::now(), before);
        blocked.await.unwrap();
    }
}
