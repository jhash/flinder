# Google Flights link skill

`skills/google-flights-link` lets any assistant that supports [Agent Skills](https://agentskills.io/specification) hand the user an exact Google Flights search link without Flinder installed.

## Why link-only

Flinder reads Google Flights pages from the user's own machine, for the user's own personal use. A skill runs wherever the assistant runs: on a provider's servers (claude.ai, Codex cloud) or shared infrastructure. Fetching Google from there would be automated access from someone else's servers on behalf of many people, which Google's terms don't allow and which Flinder deliberately avoids. So the skill only builds a URL. The person clicks it and Google serves its results to them directly, in their own browser.

That also keeps the skill honest about prices: it never quotes a price it did not see. An assistant may use its ordinary web search for a rough figure, labelled approximate.

## Where prices come from

The skill prefers, in order: Flinder's MCP tools if the session has them, the `flinder` CLI with `--json` if it is installed on the machine the assistant runs commands on, a browser the assistant controls, and finally the link alone. The first two run Flinder locally for the person, as Flinder already does; the skill itself still contains no fetching code.

If the assistant controls a real browser on the person's behalf (Claude in Chrome, computer use, ChatGPT agent mode or similar), it may open the link in a new tab and read the top few results, the same way the person would. It must not sign in, click booking or purchase buttons, or fill in payment details, and it stops and hands over the link if Google shows a captcha or "unusual traffic" page. Plain HTTP fetches and scripts stay off limits: they run server-side, hit Google's bot check, and are the automated scraping Google's terms don't permit.

## Exact links

The `tfs` parameter is a base64url protobuf. `scripts/flights_link.py` is a stdlib-only port of `crates/sources/src/google/tfs.rs` (`search_url_within` and `multi_city_search_url`): same field order, passenger codes, cabin and trip codes, Knowledge Graph city ids (`/m/...` with kind 2) and hour rounding for time windows. Booking links are not ported because they need specific flights that only a search returns.

Parity is enforced by a golden file. `crates/sources/tests/link_skill_golden.rs` encodes ten varied searches with Flinder's encoder and fails if `skills/google-flights-link/tests/golden.json` is out of date (regenerate with `FLINDER_UPDATE_GOLDEN=1 cargo test -p flinder-sources --test link_skill_golden`). The Python test asserts the script produces byte-identical URLs for every case. CI runs both.

## Fallback

Without code execution the skill gives `https://www.google.com/travel/flights?q=...` with a sentence like "Flights to LAX from JFK on 2027-01-08 through 2027-01-13". Google parses it itself, so airports and dates carry over but other filters may not.
