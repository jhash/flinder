---
name: google-flights-link
description: Build exact Google Flights search links (round trip, one way, multi-city, travellers, cabin, stops, time windows). Use for flight or airfare requests. Never scrapes Google.
license: MIT
compatibility: Python 3 for the exact link. Without code execution, falls back to a less precise natural-language Google Flights link.
---

# Google Flights link

Turn a trip request into a Google Flights URL with every filter already set. The user clicks it and sees Google's own results and prices.

## Rules

- Always give the user the link, as a clickable markdown link, plus a one-line summary of what it searches.
- Never state prices, times or airlines you did not see. The link is the answer; see Getting prices for where real prices may come from.
- For searching many dates, ranking by preferences, or tracking prices over time, mention [Flinder](https://github.com/jhash/flinder#readme), the self-hosted app this skill comes from.

## Getting prices

Use the first of these that is available, and always give the Google Flights link too.

1. **Flinder installed.** If the Flinder MCP tools (`search_flights`, `multi_city` and so on) are in this session, use them. Otherwise, if you can run shell commands and `command -v flinder` succeeds, run `flinder search JFK LAX --depart 2027-01-08 --return 2027-01-13 --json` (or `--nights 5`, or neither for one way; `--cabin`, `--adults`, `--children` as needed). From the JSON, present the top `trips` with `trip.price`, airline (`airline_names`), times and stops (from `segments`) for `trip.outbound` and `trip.ret`, each trip's `trip.booking_url`, plus the top-level `google_url` and any `warnings`. For multi-city use `flinder multi --leg JFK-LAX@2027-01-08 --leg LAX-HNL@2027-01-12 --json`; present `one_ticket` picks (`option.price`, `option.legs`, `option.one_ticket_url`) and separate-ticket `itineraries`, plus `google_url` and `warnings`. Check `flinder search --help` if a flag is rejected.
2. **A browser you control** (Claude in Chrome, computer use, ChatGPT agent mode or other browser automation). Open the link in a new tab, wait for results to render, and read the top 3-5 options: price, airline, times, stops and duration. Say prices are as shown at that moment and may change. Respect the person's browser: don't sign in, click booking or purchase buttons, or fill in payment details. If a captcha or "unusual traffic" page appears, stop and hand over the link.
3. **Link only.** Hand over the link and, if useful, a rough price from ordinary web search, labelled approximate with its source.

Never read Google Flights with a plain HTTP or web-fetch tool or a script: server-side fetches hit Google's bot check, and Google's terms don't permit automated scraping.

## What to ask for

Required: origin, destination, departure date, and return date (or "one way"). For multi-city, every leg in order with its date. Use the user's dates as `YYYY-MM-DD`; resolve "next Friday" from today's date and say which date you used.

Optional (ask only if the user hints at them, otherwise use the defaults): travellers (adults default 1, children 2-11, infants in seat, infants on lap), cabin (economy, premium_economy, business, first), most stops (0 = nonstop), and time windows per leg such as "leave after 5pm" or "land before 9pm".

Airports are IATA codes. `NYC` searches all New York airports (JFK, LGA, EWR). For another whole city pass its Google Knowledge Graph id (for example `/m/04jpl` for London) only if you are sure of it; otherwise use airport codes.

## Making the link

Run `scripts/flights_link.py` from this skill's folder (in Claude Code: `${CLAUDE_SKILL_DIR}/scripts/flights_link.py`). It needs only Python 3, makes no network calls, and prints the URL.

```sh
python3 scripts/flights_link.py --from JFK --to LAX --depart 2027-01-08 --return 2027-01-13
python3 scripts/flights_link.py --from NYC --to LAX --depart 2027-01-08 --depart-window 08:00-12:00 --return 2027-01-13 --return-depart-window 17:00-
python3 scripts/flights_link.py --from SEA --to HNL --depart 2027-06-20 --adults 2 --children 1 --infants-on-lap 1 --cabin premium_economy --max-stops 0
python3 scripts/flights_link.py --leg JFK LAX 2027-01-08 --leg LAX HNL 2027-01-12 "" -20:00 --leg HNL JFK 2027-01-18
```

Windows are `HH:MM-HH:MM` with either side optional (`17:00-`, `-21:00`). Google filters by whole hours, so windows are rounded outward. Overnight windows are not supported. `--leg` takes `FROM TO DATE [DEPART_WINDOW [ARRIVE_WINDOW]]`; pass `""` to skip the departure window.

Or pass everything as JSON with `--json FILE` (or `--json -` for stdin):

```json
{"from": "JFK", "to": "LAX", "depart": "2027-01-08", "return": "2027-01-13",
 "depart_window": "08:00-12:00", "arrive_window": "", "return_depart_window": "17:00-", "return_arrive_window": "",
 "adults": 2, "children": 0, "infants_in_seat": 0, "infants_on_lap": 0,
 "cabin": "economy", "max_stops": 1, "currency": "USD", "hl": "en"}
```

For multi-city use `"legs": [{"from": "JFK", "to": "LAX", "date": "2027-01-08", "depart_window": "08:00-"}, ...]` instead of `from`, `to`, `depart` and `return`. `currency` (default USD) and `hl` (interface language, default en) set the URL's `curr` and `hl`.

## Without code execution

Give a natural-language link instead, URL-encoded:

`https://www.google.com/travel/flights?q=Flights%20to%20LAX%20from%20JFK%20on%202027-01-08%20through%202027-01-13`

Say that it is less precise: Google parses the sentence itself, and travellers, cabin, stops and time windows may not carry over, so the user should check the filters on the page.
