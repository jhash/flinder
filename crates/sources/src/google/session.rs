use std::sync::Mutex;

use flinder_core::SourceError;
use reqwest::StatusCode;

use crate::http::Page;

const CONSENT_COOKIE: &str = "CONSENT=YES+";
const NID_PREFIX: &str = "NID=";

#[derive(Default)]
pub struct CookieJar {
    nid: Mutex<Option<String>>,
}

impl CookieJar {
    pub fn current(&self) -> Option<String> {
        self.nid.lock().unwrap().clone()
    }

    pub fn header(nid: Option<&str>) -> String {
        match nid {
            Some(nid) => format!("{CONSENT_COOKIE}; {nid}"),
            None => CONSENT_COOKIE.to_string(),
        }
    }

    pub fn keep(&self, cookies: &[String]) {
        if let Some(nid) = cookies.iter().find(|c| c.starts_with(NID_PREFIX)) {
            *self.nid.lock().unwrap() = Some(nid.clone());
        }
    }

    pub fn forget(&self, used: Option<&str>) {
        let mut nid = self.nid.lock().unwrap();
        if nid.as_deref() == used {
            *nid = None;
        }
    }
}

pub fn blocked_reason(page: &Page) -> Option<&'static str> {
    if page.status == StatusCode::TOO_MANY_REQUESTS {
        return Some("Google rate limited the request (429)");
    }
    if page.status.is_redirection() {
        return redirect_reason(page.location.as_deref().unwrap_or_default());
    }
    body_reason(&page.body)
}

fn redirect_reason(location: &str) -> Option<&'static str> {
    if location.contains("/sgsync") {
        Some("Google sent a verification challenge (sgsync)")
    } else if location.contains("/sorry/") {
        Some("Google sent an unusual traffic captcha")
    } else if location.contains("consent.google.") {
        Some("Google sent a cookie consent page")
    } else {
        None
    }
}

fn body_reason(body: &str) -> Option<&'static str> {
    if body.contains("<title>Verifying...</title>") {
        Some("Google sent a verification challenge (sgsync)")
    } else if body.contains("unusual traffic") {
        Some("Google sent an unusual traffic captcha")
    } else if body.contains("consent.google.") && body.contains("<form") {
        Some("Google sent a cookie consent page")
    } else {
        None
    }
}

pub fn classify_failure(page: &Page, parse_error: SourceError) -> SourceError {
    match blocked_reason(page) {
        Some(reason) => SourceError::Blocked(reason.into()),
        None if !page.status.is_success() => SourceError::Http(format!("status {}", page.status)),
        None => parse_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(status: u16, location: Option<&str>, body: &str) -> Page {
        Page {
            status: StatusCode::from_u16(status).unwrap(),
            location: location.map(str::to_string),
            cookies: Vec::new(),
            body: body.into(),
        }
    }

    #[test]
    fn jar_keeps_only_the_nid_cookie() {
        let jar = CookieJar::default();
        jar.keep(&["AEC=x".into(), "NID=good".into()]);
        assert_eq!(jar.current().as_deref(), Some("NID=good"));
        assert_eq!(
            CookieJar::header(jar.current().as_deref()),
            "CONSENT=YES+; NID=good"
        );
    }

    #[test]
    fn jar_keeps_its_nid_when_a_page_sets_none() {
        let jar = CookieJar::default();
        jar.keep(&["NID=good".into()]);
        jar.keep(&["AEC=x".into()]);
        assert_eq!(jar.current().as_deref(), Some("NID=good"));
    }

    #[test]
    fn forgetting_a_stale_nid_keeps_a_newer_one() {
        let jar = CookieJar::default();
        jar.keep(&["NID=newer".into()]);
        jar.forget(Some("NID=older"));
        assert_eq!(jar.current().as_deref(), Some("NID=newer"));
        jar.forget(Some("NID=newer"));
        assert_eq!(jar.current(), None);
        assert_eq!(CookieJar::header(None), "CONSENT=YES+");
    }

    #[test]
    fn sgsync_redirect_is_blocked() {
        let p = page(
            302,
            Some("https://www.google.com/sgsync?url=https://www.google.com/travel/flights&sig=s"),
            "",
        );
        let err = classify_failure(&p, SourceError::Parse("ds:1 script not found".into()));
        assert!(matches!(err, SourceError::Blocked(ref r) if r.contains("sgsync")));
    }

    #[test]
    fn sorry_redirect_and_429_are_blocked() {
        let sorry = page(
            302,
            Some("https://www.google.com/sorry/index?continue=x"),
            "",
        );
        assert!(blocked_reason(&sorry).unwrap().contains("captcha"));
        assert!(
            blocked_reason(&page(429, None, ""))
                .unwrap()
                .contains("429")
        );
    }

    #[test]
    fn consent_page_is_blocked() {
        let body = "<form action=\"https://consent.google.com/save\" method=\"POST\"></form>";
        assert!(
            blocked_reason(&page(200, None, body))
                .unwrap()
                .contains("consent")
        );
    }

    #[test]
    fn unrelated_redirect_is_an_http_error() {
        let p = page(302, Some("https://www.google.com/elsewhere"), "");
        let err = classify_failure(&p, SourceError::Parse("ds:1 script not found".into()));
        assert!(matches!(err, SourceError::Http(ref m) if m.contains("302")));
    }

    #[test]
    fn plain_page_without_data_keeps_the_parse_error() {
        let err = classify_failure(
            &page(200, None, "<html></html>"),
            SourceError::Parse("ds:1 script not found".into()),
        );
        assert!(matches!(err, SourceError::Parse(_)));
    }
}
