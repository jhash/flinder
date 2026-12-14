use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};

pub fn to_html(markdown: &str) -> String {
    let mut out = String::new();
    html::push_html(&mut out, safe_events(markdown).into_iter());
    out
}

fn safe_events(markdown: &str) -> Vec<Event<'_>> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut open_links = Vec::new();
    let mut in_code_block = false;
    let mut events = Vec::new();
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Html(raw) | Event::InlineHtml(raw) => events.push(Event::Text(raw)),
            Event::SoftBreak => events.push(Event::HardBreak),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                let safe = is_safe_url(&dest_url);
                if safe {
                    events.push(Event::Html(anchor(&dest_url).into()));
                }
                open_links.push(safe);
            }
            Event::End(TagEnd::Link) => {
                if open_links.pop().unwrap_or(false) {
                    events.push(Event::Html("</a>".into()));
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                events.push(Event::Start(Tag::CodeBlock(kind)));
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                events.push(Event::End(TagEnd::CodeBlock));
            }
            Event::Text(text) if open_links.is_empty() && !in_code_block => {
                push_autolinked(&mut events, text)
            }
            other => events.push(other),
        }
    }
    events
}

fn push_autolinked<'a>(events: &mut Vec<Event<'a>>, text: CowStr<'a>) {
    let mut rest: &str = &text;
    if find_url(rest).is_none() {
        events.push(Event::Text(text));
        return;
    }
    while let Some((start, end)) = find_url(rest) {
        if start > 0 {
            events.push(Event::Text(rest[..start].to_string().into()));
        }
        let url = &rest[start..end];
        events.push(Event::Html(anchor(url).into()));
        events.push(Event::Text(url.to_string().into()));
        events.push(Event::Html("</a>".into()));
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        events.push(Event::Text(rest.to_string().into()));
    }
}

fn find_url(text: &str) -> Option<(usize, usize)> {
    let start = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| text.find(scheme))
        .min()?;
    let tail = &text[start..];
    let length = tail
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        .unwrap_or(tail.len());
    let url = tail[..length].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
    Some((start, start + url.len()))
}

fn is_safe_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
        || (url.starts_with('/') && !url.starts_with("//"))
}

fn anchor(url: &str) -> String {
    format!(
        r#"<a href="{}" target="_blank" rel="noopener noreferrer">"#,
        attribute(url)
    )
}

fn attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::to_html;

    #[test]
    fn bold_lists_and_paragraphs_render() {
        let html = to_html("**JFK** is home.\n\n- one\n- two");
        assert!(html.contains("<strong>JFK</strong>"), "{html}");
        assert!(html.contains("<ul>\n<li>one</li>"), "{html}");
    }

    #[test]
    fn tables_render() {
        let html = to_html("| From | Price |\n|---|---|\n| JFK | $347 |");
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("<td>$347</td>"), "{html}");
    }

    #[test]
    fn raw_html_is_escaped_not_injected() {
        let html = to_html("hi <script>alert(1)</script> <img src=x onerror=alert(1)>");
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn web_links_open_in_a_new_tab() {
        let html = to_html("[Book](https://www.google.com/travel/flights/booking?tfs=a&b=1)");
        assert!(
            html.contains(r#"<a href="https://www.google.com/travel/flights/booking?tfs=a&amp;b=1" target="_blank" rel="noopener noreferrer">Book</a>"#),
            "{html}"
        );
    }

    #[test]
    fn script_links_lose_their_href() {
        let html = to_html("[click](javascript:alert(1)) and [x](data:text/html,hi)");
        assert!(!html.contains("javascript:"), "{html}");
        assert!(!html.contains("data:"), "{html}");
        assert!(html.contains("click"), "{html}");
    }

    #[test]
    fn images_render_as_their_alt_text() {
        let html = to_html("![tracker](https://evil.example/pixel.png)");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("tracker"), "{html}");
    }

    #[test]
    fn single_line_breaks_are_kept() {
        assert!(to_html("Dec 19\nDec 20").contains("Dec 19<br />\nDec 20"));
    }

    #[test]
    fn code_blocks_keep_urls_as_text() {
        let html = to_html("```\ncurl https://example.com/x\n```");
        assert!(!html.contains("<a "), "{html}");
        assert!(html.contains("curl https://example.com/x"), "{html}");
    }

    #[test]
    fn bare_urls_become_links() {
        let html = to_html("See https://www.google.com/travel/flights?tfs=x now");
        assert!(
            html.contains(r#"<a href="https://www.google.com/travel/flights?tfs=x""#),
            "{html}"
        );
    }
}
