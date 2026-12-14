pub mod parse;
pub mod session;
pub mod tfs;

use std::time::Duration;

use async_trait::async_trait;
use flinder_core::{
    CalendarQuery, DatePrice, FareSource, SearchQuery, SearchResult, Segment, SourceError,
};

use crate::http::{HttpClient, Page};
use session::CookieJar;

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
const DS1_OPEN: &str = "<script class=\"ds:1\"";
const SCRIPT_CLOSE: &str = "</script>";
const MAX_ATTEMPTS: u32 = 5;
const BLOCKED_BACKOFF: Duration = Duration::from_secs(2);

pub struct GoogleFlights {
    http: HttpClient,
    jar: CookieJar,
}

impl GoogleFlights {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            jar: CookieJar::default(),
        }
    }

    async fn fetch(&self, url: &str, nid: Option<&str>) -> Result<Page, SourceError> {
        let cookie = CookieJar::header(nid);
        self.http
            .get_page(
                url,
                &[
                    ("User-Agent", USER_AGENT),
                    ("Accept-Language", "en-US,en;q=0.9"),
                    ("Cookie", &cookie),
                ],
            )
            .await
    }

    async fn results(&self, url: String, currency: &str) -> Result<SearchResult, SourceError> {
        let mut last_block = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(BLOCKED_BACKOFF * attempt).await;
            }
            let nid = self.jar.current();
            let page = self.fetch(&url, nid.as_deref()).await?;
            match ds1_of(&page) {
                Ok(js) => {
                    self.jar.keep(&page.cookies);
                    let mut result = parse::parse_ds1(js, currency)?;
                    result.google_url = Some(url);
                    return Ok(result);
                }
                Err(SourceError::Blocked(reason)) => {
                    tracing::debug!(attempt, %reason, "google blocked, retrying with a fresh session");
                    self.jar.forget(nid.as_deref());
                    last_block = reason;
                }
                Err(e) => return Err(e),
            }
        }
        Err(SourceError::Blocked(format!(
            "{last_block}, still blocked after {MAX_ATTEMPTS} attempts"
        )))
    }
}

fn ds1_of(page: &Page) -> Result<&str, SourceError> {
    if !page.status.is_success() {
        return Err(session::classify_failure(
            page,
            SourceError::Http(format!("status {}", page.status)),
        ));
    }
    extract_ds1(&page.body).map_err(|e| session::classify_failure(page, e))
}

fn extract_ds1(html: &str) -> Result<&str, SourceError> {
    let start = html
        .find(DS1_OPEN)
        .ok_or_else(|| SourceError::Parse("ds:1 script not found".into()))?;
    let rest = &html[start + DS1_OPEN.len()..];
    let body = rest
        .split_once('>')
        .ok_or_else(|| SourceError::Parse("unterminated ds:1 tag".into()))?
        .1;
    body.split_once(SCRIPT_CLOSE)
        .map(|(js, _)| js)
        .ok_or_else(|| SourceError::Parse("unterminated ds:1 script".into()))
}

#[async_trait]
impl FareSource for GoogleFlights {
    fn name(&self) -> &'static str {
        "google"
    }

    async fn search(&self, q: &SearchQuery) -> Result<SearchResult, SourceError> {
        let mut result = self
            .results(tfs::search_url(&tfs::priced_query(q)), &q.currency)
            .await?;
        result.google_url = Some(tfs::search_url(q));
        Ok(result)
    }

    async fn return_options(
        &self,
        q: &SearchQuery,
        outbound: &[Segment],
    ) -> Result<SearchResult, SourceError> {
        if q.dates.ret.is_none() {
            return Err(SourceError::Unsupported);
        }
        let priced = tfs::priced_query(q);
        self.results(tfs::return_options_url(&priced, outbound), &q.currency)
            .await
    }

    async fn calendar(&self, _q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        Err(SourceError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_ds1_body() {
        let html = "<script class=\"ds:0\">x</script><script class=\"ds:1\" nonce=\"n\">AF({data:[]});</script>";
        assert_eq!(extract_ds1(html).unwrap(), "AF({data:[]});");
    }

    #[test]
    fn missing_ds1_is_parse_error() {
        let err = extract_ds1("<html><script class=\"ds:2\">x</script></html>").unwrap_err();
        assert!(matches!(err, SourceError::Parse(_)));
    }

    fn page(status: u16, location: Option<&str>, body: &str) -> Page {
        Page {
            status: reqwest::StatusCode::from_u16(status).unwrap(),
            location: location.map(str::to_string),
            cookies: vec!["NID=n".into()],
            body: body.into(),
        }
    }

    #[test]
    fn verifying_page_is_blocked_not_a_parse_error() {
        let body = include_str!("../../tests/fixtures/google_sgsync_verifying.html");
        let err = ds1_of(&page(200, None, body)).unwrap_err();
        assert!(matches!(err, SourceError::Blocked(ref r) if r.contains("verification")));
    }

    #[test]
    fn sgsync_redirect_is_blocked_not_a_parse_error() {
        let location =
            "https://www.google.com/sgsync?url=https://www.google.com/travel/flights&sig=s";
        let err = ds1_of(&page(302, Some(location), "")).unwrap_err();
        assert!(matches!(err, SourceError::Blocked(_)));
    }

    #[test]
    fn results_page_yields_its_ds1_body() {
        let html = "<script class=\"ds:1\" nonce=\"n\">AF({data:[]});</script>";
        assert_eq!(ds1_of(&page(200, None, html)).unwrap(), "AF({data:[]});");
    }
}
