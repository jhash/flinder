# flinder — design

Self-hosted flight price tracker for macOS. Rust (Leptos + Axum), SQLite, no browser automation. Phase 1 covers flights only; hotels and cars are a later phase behind the same source abstraction.

## Goals

- Track trips over time with two checks a day, and chart price history the way Google Flights does (typical range, best weekday, days-before-departure curve, date grid).
- Rank results by personal preferences (time, stops, price, airlines, airports, red-eyes), defaulting to an opinionated profile that users can change.
- Explore cheap destinations from home across flexible date windows.
- Let Claude (the user's subscription) drive everything through an MCP server, plus an optional in-app chat.

## Non-goals

- Taking payment. flinder links each result to Google's booking page for that exact trip and the user books there.
- Browser automation, fingerprint spoofing, VPN rotation.
- Multi-user hosting. One local user; the web app binds to `127.0.0.1` only.

## Binary and crates

One binary, `flinder`, in a Cargo workspace:

| Crate | Responsibility |
|---|---|
| `flinder-core` | Domain types (`Airport`, `Itinerary`, `Segment`, `FareQuote`, `DateSpec`, `Preferences`), the `FareSource` trait, ranking |
| `flinder-sources` | `GoogleFlights` (search + calendar), `Travelpayouts` (calendar, cheapest-anywhere) |
| `flinder-store` | SQLite via `sqlx`, migrations, repositories |
| `flinder-analytics` | Pure functions over observations: typical band, weekday stats, lead-time curve, date grid |
| `flinder-web` | Leptos 0.8 SSR app with server-rendered SVG charts and the chat page |
| `flinder-mcp` | MCP stdio server on `rmcp` |
| `flinder` (bin) | CLI: `serve`, `check`, `mcp`, `search`, `multi`, `explore`, `track`, `list`, `history`, `prefs`, `schedule install/uninstall` |

Data lives in `~/Library/Application Support/flinder/` (`flinder.db`, `config.toml`). `config.toml` holds secrets (Travelpayouts token) and is never written to the database or logs.

## Sources

`FareSource` exposes `search(&Query) -> Vec<Itinerary>`, `return_options(&Query, outbound)` (Google only), `calendar(&CalendarQuery) -> Vec<DatePrice>` and `month_matrix(&CalendarQuery) -> Vec<DatePrice>` (Travelpayouts only); unsupported calls return `Unsupported`.

- **GoogleFlights (search):** encode the query as the protobuf behind the `tfs` URL parameter (`prost`), request `google.com/travel/flights` over `reqwest` + rustls with ordinary browser headers and a consent cookie, parse the embedded result data into itineraries plus Google's price insight (low/typical/high band). Reimplemented from the published technique, not copied from the Python library.
- **GoogleFlights (verification challenge):** since December 2026 Google answers a share of cookieless requests (about 35% in a probe on 2026-12-12) with a 302 to `/sgsync`, a "Verifying..." page that runs a BotGuard snapshot in JavaScript before it lets the browser through; flinder used to follow it and fail with "ds:1 script not found". The decision is tied to the `NID` cookie: an `NID` from a successful results page passed 55 of 55 later requests, and one handed out with a 302 failed 15 of 15. So the HTTP client stops at `/sgsync` and `/sorry/` redirects, `GoogleFlights` keeps the `NID` from its last good page, and on a challenge it drops that cookie and retries with backoff (up to 5 attempts) for a fresh draw. A plain cookie store would not work, since it would keep a challenged `NID` and fail every request after it. Challenge, captcha, consent and 429 responses surface as `SourceError::Blocked` instead of a parse error.
- **GoogleFlights (return options):** a round-trip search whose `tfs` marks the chosen outbound segments returns that outbound's return flights in the same response layout, each priced at the full round-trip total. The same parser reads it.
- **Booking links:** `tfs::booking_url` encodes the search `Info` protobuf with each leg's `FlightData` carrying field 4, the selected segments (`1` from, `2` segment departure date, `3` to, `5` carrier, `6` flight number without the carrier prefix), and points it at `google.com/travel/flights/booking`. One-way links need only the outbound; round trips need both legs. `tfs::return_options_url` is the results page with only the outbound selected, so Google shows the returns for that flight.
- **Times filter:** `FlightData` fields 8 and 9 are the earliest and latest departure hour, 10 and 11 the earliest and latest arrival hour (0 to 23). Found on 2026-11-28 by moving Google's own Times sliders on a JFK to LAX one-way search in headless Chrome and decoding the `tfs` it wrote: departure 6 AM to 8 PM and arrival 9 AM to 10 PM became `8: 6, 9: 19, 10: 9, 11: 21`, so the latest fields hold the last hour a flight may start in (a slider end of 8 PM is 19). Google writes all four once any slider moves (0 and 23 for an open side) and so does `tfs::within`. Loading a generated link shows "Times, Selected" with the same slider positions, per leg tab on multi-city (verified for 3 legs) and on Outbound and Return tabs for round trips, and Google's results drop flights outside it (8:29 PM and 9:00 PM departures and 10:09 PM arrivals gone from the filtered list). A window's `after` rounds down and its `before` rounds up to whole hours, so the link never hides a flight flinder keeps; the scraping requests stay unfiltered so the closest-flights fallback still has flights to choose from. Only results links carry times (`search_url_within`, `multi_city_search_url`); booking links select exact flights and leave them out.
- **City search:** the `tfs` place message has a kind (field 1) next to the code (field 2). A code starting with `/` (a Knowledge Graph id, `/m/02_286` for New York) is sent with kind 2, and one request returns itineraries from every airport in the city. Probe on 2026-10-14, NYC to LAX one way on Dec 20: the city request returned 264 itineraries (JFK 75, LGA 98, EWR 91) against 104 for JFK alone; a round trip Dec 20 to Dec 30 returned JFK, LGA and EWR outbounds too. The existing parser reads these responses unchanged (fixture `google_city_roundtrip_ds1.js`).
- **Google price history:** every search response also carries Google's last ~60 days of daily lowest prices for the route, stored on each check so charts have history from the first day.
- **No Google calendar endpoint:** the date-picker RPC (`GetCalendarGraph`) requires a BotGuard attestation header that only a real browser produces, so it is out of scope.
- **Travelpayouts:** official Aviasales Data API (`prices_for_dates` round trip and one way, `month-matrix`, origin-only cheapest destinations). Cached data, so it seeds pruning, explore and the cheapest-days view; Google verifies live prices. `NYC` is accepted as a city code for origin or destination and covers JFK, LGA and EWR (plus, in the month matrix, the occasional `SWF` row, which flinder drops).

### Travelpayouts evaluation (2026-10-14)

Live probes, NYC to LAX, departing Dec 19-23 and returning Dec 29 to Jan 1:

- **Round trip `prices_for_dates`:** about 22 rows a month per origin and none of the 20 requested (depart, return) pairs, so pruning had nothing to rank and fell back to the first 12 pairs, all early departures.
- **One way per day:** NYC to LAX had prices on 27 December days, LAX to NYC on 17 December and 13 January days; inside the window, 4 of 5 outbound days and 2 of 4 return days. Rows are the cheapest anything, often two-stop or into BUR or ONT, so they rank days rather than quote fares.
- **`week-matrix`:** no rows for this route. Not used.
- **`month-matrix`:** 30 of 30 December days priced, refreshed within 4 days, a few days on another LA airport (ONT) or from SWF.
- **Origin only (explore):** 140-160 destinations a month per airport.
- **Accuracy:** cached prices ran 8-16% below Google's live cheapest (one way JFK to LAX Dec 20: $292 cached, $347 live; round trip Dec 20 to Jan 10: $511 cached, $553 live).

Fixture files of real responses back every parser test. Each source is rate-limited (default one request per 2 seconds with jitter) and failures are recorded per check instead of aborting the run.

## Dates

```text
DateSpec::Exact(date)
DateSpec::Range { from, to }           // any day in the window
DateSpec::Around { date, plus_minus }  // date ± N days
TripDates { depart: DateSpec, ret: Option<ReturnSpec>, min_nights: Option<u16> }
ReturnSpec::Dates(DateSpec)            // "must leave Dec 20, back between Jan 2 and Jan 5"
ReturnSpec::Length { min_nights, max_nights }
```

`min_nights` (1–60) lets a return date range be combined with a minimum trip length. With `ReturnSpec::Dates`, pairs shorter than the minimum are skipped during expansion, before pruning and before any request. With `ReturnSpec::Length` the minimum raises the range's own minimum (stored as part of the range, so `trip_dates_text` shows the raised range), and a minimum above the maximum is an error. A one-way search rejects it ("min nights needs a return"). `parse_trip_dates` takes it as a fourth optional argument and `trip_dates_text` appends "at least N nights". It is stored in the trip's dates JSON, so no migration is needed.

Specs are bounded: a range spans at most 366 days, `date~N` allows at most ±30 days, and trip length is 1–60 nights with min ≤ max. The bounds are checked when CLI, web and MCP input is parsed and whenever a spec is deserialised from JSON, stored trips included. New input must also fall between yesterday and two years from today; stored trips may age past that window. A stored trip that fails to load is recorded as a per-trip error in the check run, and the other trips are still checked.

Expansion is lazy: pairs are generated in departure order with ascending returns and generation stops at the cap (default 60 pairs per query) to bound request volume. Date arithmetic is checked, so specs near the calendar limits cannot panic.

### Pruning with cached prices

When Travelpayouts is configured and the expansion exceeds `prune_to` (default 12) or the web cap, each pair gets a score before any Google search:

1. **Exact:** the cached round-trip price for exactly that (depart, return) pair, when one exists.
2. **Leg sum:** otherwise, the cached one-way price home to destination on the departure day plus destination to home on the return day, when both days have one. One-way searches use the outbound day alone.

The lowest scores are kept. Pairs without a score fill the remaining slots spread evenly across the list, first and last included, and with no scores at all the whole selection is evenly spaced (it used to be the first `prune_to` pairs, which biased every unpriced search to the earliest departures). The same selection serves `prune_to` and the web cap.

Calendar calls: a search from home uses the home's city code (`home.city_code`, `NYC` for the New York default and inferred for any home whose usable airports are all JFK, LGA or EWR), so it costs one round-trip call per departure month, one outbound one-way call per departure month and one return call per return month: 3 calls for a trip within one month, 4 when returns run into the next (before: 3 round-trip calls per month, one per airport, and no leg prices). Named origins, or a home with no city code, make the same calls per airport. One-way legs are fetched only for the months of pairs that still lack an exact round-trip price, so a fully priced plan costs only the round-trip calls. Rows are kept when their home side is a usable home airport or the queried city code (city queries return `origin_airport`, so rows normally name JFK, LGA, EWR or SWF; SWF is dropped) and their far side is the searched destination airport. The number of scored pairs is logged at info level. On the NYC to LAX search only 3 of the 20 pairs had a score (none exact, all Dec 29 returns): December one-way rows into LAX itself covered 3 of 5 departure days and the return rows from LAX only Dec 29, because most cached LA fares are to ONT or BUR, which flinder does not treat as LAX. If every calendar lookup fails, the plan carries a warning that the pairs were spread evenly instead; the CLI prints it, the web search lists it with the other problems and MCP search results return it as `warnings`.

## Web search

The web search page renders its form immediately and never blocks server rendering on Google. The hydrated page calls the `start_search` server function, which hands the request to an in-memory `SearchHub` and returns a job id, then polls `search_status` every 1.5 seconds until the job finishes. Each poll returns the pairs searched so far, the total, the return-phase progress, the leading option, the next 15 ranked outbound options, the ranked trips once chosen, per-pair and per-return problems, and the Google Flights link of the pair holding the best option.

- **Phases:** "Searching… N of M date pairs", then "Choosing return flights… N of M" for round trips. Until trips exist the page shows the cheapest effective outbound as a "Best so far" card above the outbound table; when the job finishes it shows the top trip as the "Best pick" card (both legs, price, effective cost, the two largest breakdown items, a large Book button) and the remaining trips below.
- **Links:** every row links to its own itinerary. A complete trip (or a one-way flight) gets "Book", its booking URL. A round-trip outbound without a chosen return gets "Pick return", the Google results page with that outbound selected. The route-level search is the secondary "All flights on Google" link.

- **Fields and URL:** a "Min nights" input sits next to Nights, and a collapsible "Times" panel (open when any window is set) holds four rows, each with optional after and before time inputs. They travel as `min_nights`, `out_dep`, `out_arr`, `ret_dep` and `ret_arr` in the text form above, so links, reloads, "Search all" and "Track this" keep them; a plain HTML post of the bracketed `times[...]` fields decodes the same way and the hydrated page rewrites the address to the plain form. Garbled or overnight windows are rejected with a plain message.
- **Chips:** each active window or minimum shows above the results ("Return departs after 12:00", "At least 4 nights") with a ✕ link to the same search without it, keeping `all=1`.
- **Warning:** search warnings such as "No flights match your times; showing the closest" or "No nonstop flights found, so these include stops" show as notes above the results, apart from the collapsed list of searches that failed.
- **Refine chat:** a "Refine" box under the results sends a message and asks Claude to change the search. The page calls `refine_search` (JSON input) with the job id, form, thread and message. The server runs `claude -p` with no tools and no MCP servers (see Claude integration), the prompt holding today's date, the form, the saved preferences, the top 5 rows of the job's latest snapshot and the thread. Claude returns `{reply, changes}`, where `changes` names any of `from`, `to`, `depart`, `ret`, `nights`, `min_nights`, `adults`, `children`, `infants`, `out_dep`, `out_arr`, `ret_dep`, `ret_arr` in the URL text forms, an empty string clearing a field. The server applies the changes and validates the result exactly as `start_search` does; a failure is shown as an error in the thread and nothing changes. On success the page writes the new form to the URL and the watcher starts the search, and the reply is added with a list of what changed ("Return departs: after 12:00"). No changes is a plain answer. The thread lives in browser memory, is capped at the last 10 messages and is cleared when the main form is submitted. A turn times out after 90 seconds ("Claude did not answer in time"). "Dig deeper" opens `/chat?draft=…` with the search and thread (at most 4,000 characters) in the box, not sent.
- **Single flight:** jobs are keyed by the normalised request (uppercased airport codes, trimmed date specs, the `all` flag, minimum nights and the four windows). Starting a search identical to one still running, or one that finished less than 10 minutes ago, returns the existing job, so reloads and duplicate tabs do not queue more Google requests behind the shared rate limiter.
- **Cancellation:** a running job nobody has polled for 30 seconds is aborted (a sweeper runs every 10 seconds, and every start or poll sweeps too). Finished jobs are evicted after 10 minutes.
- **Web cap:** interactive searches cover at most 6 date pairs. With Travelpayouts configured they are the 6 calendar-cheapest of the pairs a full search would cover; otherwise they are spread evenly across that list, first and last included. A capped result offers "Search all N", which reruns with `all=1` and the normal limits (expansion cap, then calendar pruning to 12). The CLI, MCP server and scheduled checks are not capped.
- The engine exposes `plan_pairs`, `plan_pairs_capped` and `search_with_progress` (planned total first, each finished pair, then `ChoosingReturns(total)` and `ReturnsChecked(done)` for round trips) for this; `search` delegates to them.

## Passengers

Every search, tracked trip and link carries a party (`Passengers`: adults 1–9, children, infants in seat, lap infants; at most 9 in all and no more lap infants than adults). Callers that do not say use `default_adults` (shipped as 1) and `default_children` (0) from preferences (`flinder prefs set adults 2`, the prefs page, or MCP `set_preferences`).

- **Web:** the search form's Travellers picker (adults, children, lap infants) submits `adults`, `children` and `infants` with the other fields, so the party lives in the URL; reload, back/forward, shared links, "Search all" and "Track this" keep it. A URL without them uses the saved defaults. The party is part of the single-flight job key.
- **CLI:** `--adults` and `--children` on `search` and `track`. **MCP:** `adults` and `children` on `search_flights`, `flexible_dates` and `track_trip` (`explore` takes `adults` and `children` with the same prefs defaults as search, and ranks with the scaled amounts). Search, planning and cheapest days reject an invalid party before any request; explore clamps adults to 1–9 and rejects any other invalid mix. Travelpayouts cached prices stay per adult where they only compare days or pairs with each other (cheapest days, pair pruning; the pages label them per adult). For explore see below.
- **Links:** the party is encoded into every `tfs` (passenger codes 1 adult, 2 child, 3 lap infant, 4 infant in seat, as Google's own picker writes them), so Google opens the results, return choice and booking pages for the same party.
- **Infants:** Google's server-rendered results page carries no itineraries when the party includes an infant (lap or in seat; its own page loads those results client-side), so the Google source fetches prices for adults and children only and keeps the infants in the returned results link and in every link flinder builds. Prices then say "infant fares not included" (lap infants fly free on US domestic routes and usually pay about 10% of the adult fare abroad).
- **Tracking:** trips store the full mix (migration `0002` adds `children`, `infants_in_seat`, `infants_on_lap`, defaulting to 0 for existing rows); checks, alerts and the trip page links use it. A target price compares against the party total.

**Price semantics:** Google returns the total for the whole party, not a per-person fare (checked live on JFK→LAX: a $205 one-adult fare came back as $409 for two adults, and some fares jump when fewer seats are left at the cheapest price). flinder shows that total as the price with "total for 2 adults · $205 per person" beside it; per person is the total divided by adults plus children, the travellers Google prices (see Infants), rounded.

**Ranking a party:** preference amounts (time value, stop penalty, airport penalties, red-eye penalty, late-arrival cost, airline bonus) are per traveller, so ranking multiplies each by the number of priced travellers (adults plus children, the same count the price covers) before scoring the party total. The effective cost is then the party's cost and the order is the same as ranking per-person prices with the unscaled amounts, so a pair's price no longer swamps the penalties as the party grows.

## Preferences and ranking

Ranking converts each option into an **effective cost** in dollars so the order is explainable:

```text
effective = price
          + hours_total × time_value
          + stops × stop_penalty
          + airport_penalty(home side of each leg)
          + redeye_penalty (per leg)
          + late_arrival_cost (per leg)
          + times_cost (minutes outside the time windows)
          − airline_bonus
```

Hard exclusions run before scoring. The UI and MCP results show the breakdown.

### Time windows

A time window is an optional `after` and `before` local clock time (`TimeWindow`), written `HH:MM-HH:MM` with either side optional (`12:00-`, `-18:00`); an empty string is no window, and an overnight window (`after` later than `before`, or equal) is rejected. A leg has a departure and an arrival window (`LegTimes`) and a trip has an outbound and a return leg (`TripTimes`). Windows compare against the local clock Google reports, the first segment's departure and the last segment's arrival, so no timezone database is needed. The distance to a window is the minutes before `after` or past `before`, and a leg's distance sums its departure and arrival windows. An arrival on a later calendar day than the leg's departure (a red-eye landing at 05:00 the next morning) counts as after any same-day `before` bound, by the whole days it adds plus its clock time past the bound, so it fails an `arrive: "-21:00"` window and meets any `after` bound; its note reads "arrives 05:00 next day, 8h after 21:00".

- **Soft (preferences):** `Preferences.times` and `early_late_per_hour` (default $50, scaled per traveller by `for_party`) add the `times_cost` adjustment, labelled "times", with a note such as "Return departs 06:00, 1h before 07:00". The cost is charged by the minute. A multi-city leg arriving home uses the return window, every other leg the outbound window. Existing databases read the defaults.
- **Hard (search):** `SearchRequest.times` filters flights. Outbounds outside `times.outbound` are dropped after all pairs are searched and before the top `booking_candidates` are picked, so return lookups go to flights that qualify; returns outside `times.ret` are dropped before trips are scored, per outbound. When a stage would drop everything, the 3 closest to the window (smallest distance, then effective cost) are kept with a note such as "Outside your times: departs 06:00, 6h before 12:00", and the result warns "No flights match your times; showing the closest". A pair left with no flights in the window reports "No flights in your times". Progress rows during a search are filtered to the outbound window. One-way searches use only the outbound window. Tracked trips store their windows in `times_json` (migration `0003_trip_times`) and scheduled checks pass them into the search.

- **Stop limit fallback:** `max_stops` is sent to Google as its Stops filter, so a route with no flights inside the limit used to come back as "no results" on every pair (NYC to BUR has no nonstops, so a nonstop-only profile found nothing). When a pair finds nothing usable within the limit, it is searched again without it, and once that finds flights the rest of the search and the return lookups go without the limit too; if outbounds fit but no return does, the returns are fetched again without it. The result warns "No nonstop flights found, so these include stops" (or "at most N stops"), and the stop penalty still ranks any flight within the limit first. A blocked or failed request is reported as before instead of triggering the wider search. This fallback applies only to the `max_stops` preference.
- **Strict preferences:** `Preferences.strict` (default false, so saved preferences without it read as before) turns the soft rules into exclusions. `score` drops a leg whose late-arrival or times cost is above 0, so a flight landing past the bedtime cutoff or outside a time window never ranks, and `rank::without_stop_limit` returns `None`, so the stop limit fallback above never runs and a route with nothing inside `max_stops` comes back empty instead of showing flights with stops. When no complete trip survives and nothing failed, the result warns "No trips fit your strict preferences (bedtime, times and stop limit), so nothing is shown" (an explicit `max_stops` keeps its own warning). The test is the cost, not the clock, so setting `late_arrival_per_hour` or `early_late_per_hour` to 0 still switches that rule off, and a red-eye allowed by the red-eye rule still skips the bedtime rule. Hard search windows (`SearchRequest.times`) keep their closest-flights fallback, since those are one-off asks rather than saved rules. The web form shows it as a "Hard limits" checkbox, the CLI as `flinder prefs set strict true`, and MCP through the `strict` field of `get_preferences` and `set_preferences`.
- **Explicit stop limits:** a tracked trip can carry its own `max_stops` (column `trips.max_stops`, migration `0004_trip_max_stops`; NULL, the value for every trip saved before it, follows the preference), and `SearchRequest.max_stops` carries it, or a one-off limit from `search_flights` or `flinder search --max-stops`, into the search. An explicit limit replaces the preference's limit and is a hard limit: it is sent as Google's Stops filter on every outbound and return request and never widened. Ranking drops any itinerary with more stops on either leg than the limit, so results stay inside it even if Google's filter lets a longer itinerary through. When no complete trip fits and nothing failed, the result warns "No trips with at most N stops each way found; this search is limited to N stops" (or the nonstop wording) instead of showing flights with more stops. Limits run 0 to 2, the values Google's Stops filter offers (nonstop, 1 stop or fewer, 2 stops or fewer); larger values are rejected. Scheduled checks pass each trip's limit, and the trip page shows it and builds its Google link with it.

### Two-stage ranking

Google's round-trip results list outbound flights priced at the cheapest round-trip total, so a complete trip needs a second request per outbound.

1. **Outbounds:** every pair's results are ranked as today, one leg each (time, stops, home origin, red-eye, late arrival).
2. **Complete trips:** the top `booking_candidates` outbounds across all pairs (config, default 4) each fetch their return options. Every outbound + return combination is scored over both legs: time over both durations, stops of both legs, the red-eye rule per leg (an exclusion on either leg drops the trip), the airport tier on the home side of each leg (outbound origin, return destination, so an `EWR` return arrival is a last resort and is dropped when a `JFK`/`LGA` trip exists), avoided airlines on either leg exclude, and the airline bonus applies once only when every segment of both legs qualifies. Price is the round-trip total. The top `top_trips` (default 5) are kept, each with its booking URL.

A failed return lookup is recorded in `trip_errors` and the other candidates still rank. If no complete trip survives, the top outbounds are returned as incomplete trips linking to their return choices. One-way searches skip step 2: each outbound is already a complete trip with a booking URL. The ranked outbound of a chosen trip also carries that trip's booking URL, so tracked-trip observations store it in `best_json`.

**City search:** a search from home with a city entity (`home.city_entity`, `/m/02_286` for New York, inferred like the city code) asks Google once per pair for the whole city. Itineraries from airports outside the usable home set are dropped, so airport tiers and the last-resort rule still rank JFK, LGA and EWR as before, and links and return lookups use each itinerary's real airport. If the city request fails or yields nothing usable, the pair is searched once per home airport as before. The city result holds fewer itineraries per airport than a single-airport search (JFK 75 against 104 in the probe), so a preferred or acceptable home airport missing from it entirely is searched on its own; last-resort airports are not.

**Request counts:** a search from home costs one Google request per date pair (one per pair per airport when named origins are given or the city request falls back), plus up to `booking_candidates` return lookups for round trips (none for one way), plus the calendar calls above. The NYC to LAX round trip from the evaluation (20 pairs pruned to 12) measured 43 requests in 108 seconds before this change (36 Google searches, 4 return lookups, 3 calendar calls) and 20 requests in 52 seconds after (12 Google searches, 4 return lookups, 4 calendar calls). Scheduled checks use the same search, so each tracked round trip adds up to 4 return lookups per check.

### Arrival before bedtime

Each leg's final arrival, in home time, should land by `bedtime − bedtime_buffer_minutes` (defaults 23:00 and 120, so 21:00). Later arrivals cost `late_arrival_per_hour` (default $75) per hour late, pro-rated by the minute, shown as "late arrival" with a note such as "Lands 20:46 local (23:46 home), 2h46 past 21:00". There is no timezone database: a leg leaving a home airport lands at its local departure time plus the leg's total duration in home time; a leg arriving at a home airport already lands in home time; any other leg skips the rule. Arrivals between midnight and 04:00 count against the previous night. A red-eye leg allowed by the red-eye rule skips this penalty. Missing fields in saved preferences default on read, so existing databases pick the rule up without other values changing.

Default profile (editable in the web app, CLI, and MCP):

| Setting | Default |
|---|---|
| Home | New York: `JFK` preferred, `LGA` acceptable (+$25), `EWR` last resort |
| Last resort rule | `EWR` options are dropped whenever any `JFK`/`LGA` option exists |
| Time value | $40 per hour of total travel time |
| Stop penalty | $75 per stop |
| Preferred airlines | Delta and SkyTeam partners, JetBlue (−$40 each) |
| Red-eyes | Excluded, unless the overnight segment is ≥ 8h; then allowed with +$150 |
| Bedtime | 23:00 home time with a 120-minute buffer; later arrivals +$75 per hour |
| Times | Outbound and return departures after 07:00, no arrival windows; +$50 per hour outside a window |

A segment is a **red-eye** when it departs between 21:00 and 03:59 local time and arrives on a later calendar day or before 08:00 local time.

Airport tiers are `Preferred`, `Acceptable(penalty)`, `LastResort`, `Never`. Home is a named set of tiered airports, so users anywhere can configure it. Preferences are stored in SQLite and seeded with the defaults on first run. The web app, CLI and MCP `set_preferences` all run the same validation before saving: airport and airline codes are uppercased and checked (three characters for airports, two for airlines), at least one home airport must not be `Never`, the currency is a three-letter code, the home has a name, and penalties, time value, airline bonus, late-arrival cost and the cost outside time windows are non-negative, every time window parses and is not overnight, the bedtime is `HH:MM` and the buffer is 0–720 minutes. A search with no origin and no usable home airport is an error.

### Preferences form

The web page edits preferences with structured controls instead of the CLI's `key value` strings: a home name, a metro picker that fills the home airports, one row per airport (searchable airport picker, tier select, a dollar input shown only for "OK with an extra cost"), airline multi-selects with removable chips, alliance checkboxes listing their members, a red-eye segmented control whose hour and dollar inputs appear only for "Only on long flights", a max-stops select, a bedtime time input with an hours-and-minutes buffer, a Times card with four windows (out departs, out arrives, return departs, return arrives, each an optional after and before time input) beside a dollar input for the cost outside your times, a Hard limits checkbox for `strict`, and dollar inputs with a currency symbol prefix, thousands separators on blur, arrow-key and +/− stepping.

- **State:** `PrefsForm` (`crates/web/src/prefs_form.rs`) holds every control as text, so a half-typed value never throws away input. `PrefsForm::from_prefs` fills it from saved preferences; `apply(base)` turns it back into `Preferences` on top of the saved value, so fields the form does not know about survive, or returns per-field `Issue`s with plain messages. The page shows the same issues inline as you type, and Save focuses the first invalid field instead of posting.
- **Saving:** the `save_prefs` server function takes `PrefsForm`, runs `apply` and then the engine's shared `validate`, and stores the result. Field names are bracketed (`prefs[airports][0][tier]`), so the page also posts as a plain HTML form before hydration; airport and airline fields accept a typed code ("bos") or a picked label ("Logan International Airport (BOS)"). The CLI and MCP keep using `prefs_edit`.
- **Adding a field:** add it to `PrefsForm`, read it in `from_prefs`, write it in `apply` (with an `Issue` on bad input), and add one control with `field!(form, name)`. The separate-ticket gap for multi-city trips is an hours input (0–48). Default adults and children are selects checked like a search party (1–9 adults, 0–8 children, at most 9 in all). The metro picker sets `home.city_code` to the metro's IATA city code (none for metros without one) and `home.city_entity` from `KNOWN_CITIES`, keeping a saved entity when the code is unchanged. The page notes that every amount is per traveller, matching `Preferences::for_party`.
- **Why paying more can rank first:** a panel next to the money fields explains the effective price and recomputes a worked example from the current form values by calling `rank` on synthetic itineraries (a 5h nonstop against an 8h one-stop, a preferred against a neutral carrier), so the numbers are the ranking code's own. Ties on effective price go to the cheaper ticket, so the largest discount a nonstop survives is the effective-price gap minus one dollar. The examples rank with the time windows cleared and `strict` off, because the synthetic flights depart early and would otherwise pick up a times cost or be dropped. The bedtime example shows `bedtime − buffer` in home time and the same moment in Pacific time (Eastern when home is Pacific), using the home metro's standard UTC offset.

### Reference data

Compiled into `flinder-core` (`crates/core/data`, `flinder_core::places`), no network at runtime:

- `airports.tsv`: IATA code, name, city, country, size and Latin-script keywords for the ~4,100 airports with scheduled service and an IATA code in [OurAirports](https://ourairports.com/data/) (public domain). `scripts/gen_places.py` regenerates it and `countries.tsv` from the OurAirports CSVs. OurAirports has no time zones.
- `airlines.tsv`: hand-compiled IATA codes and names for every alliance member plus major US and international carriers. Codes and names are facts; no third-party database (and no ODbL data) is used.
- `metros.tsv`: hand-written metro groups (name, IATA city code where one exists, standard UTC offset, airports in order of importance), for example New York `NYC` = JFK, LGA, EWR and Los Angeles = LAX, BUR, LGB, SNA, ONT.

Search folds case and accents and ranks exact code, code prefix, city or metro prefix, every word a prefix, then substring, breaking ties by airport size and position in its metro, so "kennedy", "JFK" and "new york" all find JFK.

## Multi-city trips

A multi-city query is 2 to 6 legs in travel order. Each leg has up to 3 origin airports (empty means the usable home airports), up to 3 destination airports (same rule), an optional `DateSpec`, and an optional stay: nights at the leg's origin, counted from the day the previous leg lands. The first leg needs a date; every later leg needs a date, a stay, or both (both intersect). Stays use the trip-length bounds (1 to 60 nights). Validation rejects a leg from home to home or to its own airport, a dated leg that ends before the previous leg starts, and legs that do not share an airport where they meet (no ground gaps or open jaws, checked again after home airports are filled in).

**Date combinations:** planning cannot know arrival days, so a stay of N to M nights searches the next leg from N to M+1 days after the previous departure (one day of slack for an overnight arrival), and chaining then checks the real nights from the chosen flight's arrival. Every derived date must fall inside the searchable window (today to two years out). The space of combinations is counted exactly with a layered count over leg days (completions per leg and day, so dead ends cost nothing and the worst case, 6 legs with 1 to 60 night stays, plans in milliseconds); combinations are then picked at evenly spaced positions across the whole space in date order, so every first-leg day is represented, and the outcome reports the true uncapped count.

**What Google allows (spike, 2026-10-14):**

- A `tfs` with trip type 3 and one `FlightData` per leg opens Google's multi-city UI with every leg, the passenger count and the cabin filled in (verified for 2 and 3 legs). Two-leg searches list leg 1 options priced "entire trip"; marking leg 1's segments (field 4) shows leg 2 options for that choice, like round-trip returns.
- `/travel/flights/booking?tfs=` with the segments of every leg selected opens "Multi-city trip, Selected flights" with booking options when the airline can sell those flights as one ticket (verified AA + AA, 2 legs: $1,141 for 2 adults against $1,642 as separate one-ways). Flights on different airlines, even partners (AA + AS), show "the itinerary you selected is no longer available".
- In the browser pane used for the spike, every 3-leg multi-city results or booking page ended in "Oops, something went wrong", including Google's own re-encoded `tfs`; the leg rows were still filled correctly. That points at Google's side or the pane, not the encoding, but a 3-leg booking page is not yet verified end to end.
- Multi-city results are never server-rendered: `ds:1` has no itineraries for trip type 3, the booking page has no price in its HTML, and the `GetShoppingResults` XHR that does return them answers error 13 without the browser's BotGuard header (`X-Goog-BatchExecute-Bgr`), for one-way bodies too. flinder does not try to produce that header, so it cannot price a multi-city ticket itself.

**Search:** each leg is searched as one-way flights (one Google request per leg date per origin and destination pair, same rate limiter), ranked per leg with the same rules as any other leg. A leg leaving a home airport is scored as an outbound (home origin tier, landing in home time), a leg arriving home as a return (home destination tier, so an `EWR` arrival is a last resort), and a leg between two stops gets no airport cost and skips the bedtime rule; red-eye, avoided airline and max-stop rules apply to every leg.

**Request cap:** a search makes at most 24 requests by default (`DEFAULT_MULTI_CITY_REQUESTS`; the CLI takes `--max-requests`). When the date combinations need more, the largest evenly spaced sample (at most 400) whose distinct leg dates fit is searched. If a single combination needs more requests than the cap (one per leg and airport pair), the search is an error and makes no requests. The outcome reports the combinations searched and possible, and the requests made and needed. Example: home to LAX on Dec 19, 3 to 4 nights, LAX to HNL, 10 nights, HNL home is 6 combinations and 18 requests (3 + 3 + 12) with three home airports, about 45 seconds.

**Time windows:** each leg can carry hard `LegTimes` (`LegSpec.times`), applied with `apply_hard_window` to that leg's ranked flights before chaining, as in a single search: flights outside are dropped, or when none fit the 3 closest stay with an "Outside your times" note and the outcome warns "Leg N: No flights match your times; showing the closest". The windows go into the multi-city search links as Google's Times filter (see the Google section).

**Itineraries:** two lists, each ranked like a round trip over all legs (time and stops summed, airline bonus only when every segment qualifies, the last-resort rule over the home side of every leg) and cut to `top_trips`.

- **Separate tickets:** for each date combination, a depth-first walk takes, after each chosen leg, the top 3 next-leg options that actually connect (same airport, a later calendar day, at least `separate_ticket_buffer_hours` after landing, default 12, and the stay's nights from the arrival day). Chains are scored without cloning and kept in a bounded heap of `top_trips` (with the last-resort rule applied over every chain seen); only the winners are cloned and given URLs. Price is the sum of the one-way fares; each leg links to its own one-way booking page. Labelled "separate tickets: no protection if a leg is delayed; add buffer".
- **One ticket:** for each airline that has a single-airline option on every leg of a date combination, the best such option per leg that connects (same airport, at least an hour after landing, and the stay's nights from the arrival day). The link is the multi-city booking page for exactly those flights, which Google prices; flinder shows the one-way total for comparison. Each separate-ticket itinerary also carries the multi-city search URL for its dates and airports, so a mixed itinerary can be priced as one ticket in Google's UI.

The web page `/multi` keeps the legs in the URL (`n`, `fromN`, `toN`, `dateN`, `stayN`, `depN`, `arrN`, `adults`, `children`, `infants`; `depN` and `arrN` are optional `HH:MM-HH:MM` windows); Add leg and Remove are submit buttons that edit the legs without searching, only Search (`go=1`) runs Google requests, and Enter submits Search (a hidden default button comes first). A blank From after the first leg leaves from the previous leg's To. Tracking multi-city itineraries is a follow-up.

## Explore

`explore(TripDates, max_price?, destinations?, adults, children)`:

1. Pull Travelpayouts origin-only cached prices for each home airport across the departure months, plus targeted rows for watchlist destinations. A `destinations` shortlist limits the candidates to those codes.
2. Keep rows departing inside the depart spec whatever their cached return. Requiring the cached return to match as well kept only 8 of the 91 rows departing Dec 19-21 in the recorded JFK December cache (fixture `tp_explore_jfk_2026-12.json`), so cheap destinations disappeared. When nothing departs in the window, fall back to the month's cheapest destinations.
3. Keep the cheapest row per destination, then the cheapest N (default 15) by cached price.
4. Verify each with a live Google search for `adults` passengers (clamped to 1-9) on the requested pair closest to the cached dates (fewest days apart on departure plus return), from home (the city request, falling back to every non-`Never` airport), so ranking applies airport tiers. Hits report the verified `dates` and the cached trip's `cached_dates`.
5. Shortlisted destinations with no cached row are checked live on the first requested pair.

Prices: Google's live price is the total for the party, and Travelpayouts prices are per person, so `cached_price` is the cached fare times the priced travellers (adults plus children, the same scale as the preferences); `max_price` is per person, so cached rows are filtered on their per-person fare and live prices (on both the calendar and shortlist paths) against `max_price` times the priced travellers. `cached_price` is set only for a cached trip departing in the window, and `cache` says how it relates to the checked pair: `same_dates`, `other_dates` (cached for `cached_dates`, possibly a different trip length; the CLI and web show those dates beside it), `month_fallback` (nothing cached departs in the window, so the destination was picked from the month's cheapest and carries no cached price) and `not_cached` (a shortlisted place checked live only, shown as "no cached price"). Hits sort by live effective cost, then cached price, and those with neither come last.
6. Rank by effective cost and return destination, dates, price, Google's band, and why it ranked.

Without a Travelpayouts token explore checks only the shortlist or watchlist live. The MCP tool reports an error rather than an empty list when there is neither, because a long-running `flinder mcp` reads `config.toml` once at start: a server started before the token was added (as on 2026-10-14, server started 17:52, token added 18:32) silently explored an empty watchlist.

## Tracking and scheduling

A tracked trip stores route, `TripDates`, cabin, the passenger mix, and alert rules. Each check records one observation per concrete date pair: best effective itinerary, cheapest price, Google band, source, timestamp. When a pair is searched from several home airports, the Google band, the stored Google price history and the below-typical alert all use the insight from the best itinerary's origin (or the first origin that returned one when nothing ranked).

`flinder schedule install` writes a launchd agent (`~/Library/LaunchAgents/com.jhash.flinder.check.plist`) that runs `flinder check` every hour. `check` maps the current local time to a slot, **morning 06:00–11:59** or **evening 18:00–23:59**, and exits if that slot already has a completed run recorded. Missed slots after sleep are caught by the next hourly tick inside the window. A run lock (`check.lock` in the data dir) prevents overlaps: it holds the running process's pid and is refreshed after each trip. Another check treats the lock as stale only when that pid is no longer alive or the lock has not been touched for 6 hours (a lock without a pid falls back to the age rule). After taking the lock, a scheduled check re-reads whether its slot finished meanwhile and skips if so.

`flinder web install` writes a second agent (`com.jhash.flinder.web.plist`) that runs `flinder serve` with `KeepAlive` and `RunAtLoad`, so the web UI is up from login and launchd restarts it within 10 seconds (`ThrottleInterval`) if it exits. Install records the installing shell's `PATH` in the plist, because launchd starts agents with a minimal one and the web chat must find the `claude` CLI (rerun `flinder web install` if `claude` moves). Both agents come from one `Agent` description in `crates/flinder/src/schedule.rs` (label, arguments, log file, interval or always-on) and share install, uninstall, status and `kickstart -k` restart in `scheduler.rs`. `scripts/dev` runs `cargo leptos watch -- serve --port 3217` for editing beside it; `scripts/ship` builds a release, installs it and restarts the agent.

### Editing and deleting trips

A trip's observations and `alerts_sent` rows belong to that trip's search. When an edit changes what is searched (route, dates or `min_nights`, party, cabin, time windows or the trip's stop limit), `update_trip` deletes both in the same transaction as the update. The alternative, keeping the rows and marking them as not comparable, would need a cutoff column that every reader (latest best, price series, insights, the drop-% rule, the web pages) filters on, and old prices for a 2-person trip would still be one query mistake away from being compared with 1-person prices. Clearing `alerts_sent` also lets the new search alert again at prices the old one already reported. Renaming or changing the target keeps the history, because the prices still apply.

`google_history` is keyed by origin, destination and date pair, not by trip, and is shared by every trip on that route and dates, so neither an edit nor a delete touches it. Deletes are hard deletes: the trip, its observations and its `alerts_sent` rows go in one transaction (explicitly, not relying on `ON DELETE CASCADE`). Pausing (`active = 0`) is the non-destructive option: scheduled checks load only active trips, so a paused trip records nothing and sends no alerts.

## Alerts

Per-trip rules: below target price, below Google's typical band, or a drop of N% since the last check. Each (trip, rule, price) alerts once, with the run log in the database.

Delivery is one macOS notification per trip per check run. A run can trip several rules across a trip's date pairs; they are collected and sent together rather than one banner each. Rules that hit the same fare (same dates and price) share a line, such as `(below target, below typical)`, lines sort cheapest first, and past four lines the last becomes `+N more`. The title is the trip name. A notification that fails releases every alert mark it carried, so the next run retries them.

Notifications are posted by `Flinder.app`, a small Swift helper built from `packaging/notifier` by `scripts/notifier` (also run by `scripts/ship`) and installed to `~/Applications/Flinder.app`. It uses `UNUserNotificationCenter`, so alerts show under Flinder with its icon instead of Script Editor. Each one carries `threadIdentifier` `trip-<id>`, so Notification Center stacks alerts per trip, and the link to the trip page (`http://localhost:<port>/trips/<id>`) is stored in `userInfo`. Clicking a notification makes macOS relaunch the helper, which opens that link in the default browser and quits. The link always points at the local server on the configured `port`, not `web_url`: the notification is shown on the machine running Flinder, so the local address is always reachable there, while a proxy address such as a tailnet name may not be. `web_url` only adds an allowed host to the web server's Host and Origin checks. `flinder check` runs the helper binary directly with `--title`, `--body`, `--group` and `--url`. If the helper is missing or fails, for example because notifications are switched off for Flinder, it falls back to `osascript display notification`, which shows as Script Editor and cannot group alerts or act on a click. The fallback keeps alerts from being lost, but it logs a warning with the helper's error and the fix (turn on Flinder in System Settings > Notifications, or run `scripts/notifier`). `flinder notify-test` sends a test notification through the same path, linked to the trips page, and prints which path delivered it and the helper's error; it exits 1 when the fallback was used.

Why a bundled helper: `osascript` notifications belong to Script Editor and ignore clicks. `terminal-notifier` and `alerter` are extra Homebrew installs built on the deprecated `NSUserNotification`, and `-group` replaces the earlier notification instead of stacking with it. Notification Center only attributes a notification to an app bundle, so the helper is a minimal `LSUIElement` app (no Dock icon) built with `swiftc` and ad-hoc signed (`codesign -s -`), which is enough for local notifications. It is not built by cargo, so Linux CI is unaffected.

macOS asks for notification permission once per app. If the prompt is dismissed or the asking process exits first, the request counts as answered and macOS never asks again; after that only System Settings > Notifications > Flinder can turn notifications on. So only `flinder-notify --setup` (run by `scripts/notifier`, with someone at the keyboard) requests permission, and it waits for the answer. A normal post reads the current setting and fails fast when notifications are not allowed or not yet set up, and the check then falls back to `osascript`. A scheduled check therefore never spends the one-time prompt while nobody is watching.

## Analytics and charts

From stored observations:

- Price over time per trip, with Google's band shaded. The series merges flinder's own observations with the Google price history stored for each observed origin and date pair; the web chart, trip sparkline and MCP `price_history` share one helper.
- A trip's "latest best" is the observation with the lowest effective cost in the most recent run, shown with its price, everywhere it appears (web trip list, trip page, MCP).
- Best departure weekday and best weekday to buy (median by weekday).
- Lead-time curve: median price by days before departure.
- Date grid: cheapest fare per departure/return pair from Travelpayouts cache and flinder's own searches.
- Cheapest days (search page and MCP `flexible_dates` `cheapest_days`): the Travelpayouts month matrix for each departure month, one call per month for the home city code or per named airport, shown as a Monday-first calendar heatmap with the requested days outlined. Labelled as cached and possibly stale. Month-matrix rows are city level and cannot be filtered by airport, so the city code is used only when every airport of the city is a usable home airport (a `Never` or missing EWR makes it query JFK and LGA separately). Responses are cached in memory for 30 minutes per origin, destination, month and currency, so the web page and MCP share them. If every lookup fails, the search page says the view is unavailable and `flexible_dates` returns `cheapest_days_error`.

Observation timestamps are stored in UTC; the daily price series, lead-time curve and purchase weekday bucket them by the Mac's local date.

Charts are SVG rendered by Leptos components on the server; no client chart library.

### Visual system

Influences: [Pioneer Works](https://pioneerworks.org/) (one grotesk, black-and-white chrome, small uppercase meta lines, flat saturated color blocks) and [TypeSafe](https://typesafe.ai/) (tight grotesk headlines, mono labels in inverted boxes, crop marks, a flamingo-pink field with halftone dots, machine-style version tags). Everything lives in tokens and base styles in `crates/web/style/main.css`, so new markup that uses the existing classes (`card`, `button`, `badge`, `options`, `notice`, `empty-state`, form controls) picks it up.

- **Type:** Inter Tight for text and headings (tight tracking on `h1`, tabular figures for prices), JetBrains Mono for labels: card titles render as inverted mono tags, table headers and leg labels as small uppercase mono. Both come from Google Fonts (SIL Open Font License) with a system fallback.
- **Color:** warm paper and near-black ink, flamingo pink (`--pink`) as a surface accent (top rule, title bar, best-pick block with a CSS halftone, hover shadows, chart band), ultramarine (`--series-1`, `--link`, focus rings) for data and links, and a single-hue pink heat ramp where the cheapest step is the strongest pink in both light and dark mode, with AA-contrast price labels on every step. Dark mode swaps paper and ink and keeps the pink block with dark text. Text pairs meet WCAG AA.
- **Shape and motion:** 3px corners, 1px ink rules, crop marks on empty states and notices, buttons that lift onto a pink offset shadow on hover, a 120 ms fade for combobox lists; `prefers-reduced-motion` turns transitions and animations off.

## Claude integration

**MCP server** (`flinder mcp`, registered with `claude mcp add flinder -- flinder mcp`) exposes: `search_flights`, `flexible_dates`, `multi_city`, `explore`, `track_trip`, `list_trips`, `get_trip`, `update_trip`, `set_trip_active`, `delete_trip`, `price_history`, `insights`, `get_preferences`, `set_preferences`. Tracked trips have full CRUD so Claude edits, pauses or deletes a trip instead of tracking a duplicate (see "Editing and deleting trips"). `search_flights`, `flexible_dates` and `track_trip` accept `min_nights`, `times` (`{"outbound": {"depart": "12:00-"}, "ret": {...}}`) and `max_stops` (0-2, a hard per-leg limit, see "Explicit stop limits"), parsed and checked like the web form; bad values are tool errors. `update_trip` takes `max_stops` too: a number sets the trip's limit, `null` clears it back to the preference, and leaving it out keeps it, the same present-or-null convention as `target_price`. Every trip JSON (`track_trip`, `get_trip`, `list_trips`, `update_trip`) includes `max_stops`, null when the trip follows the preference. `search_flights` returns ranked trips with both legs, the cost breakdown and a `booking_url`, the best first with `best: true`; `flexible_dates` gives every pair a `booking_url`, puts the best trip's pair first and adds `cheapest_days` (date, price, stops, in_window, origin, destination) from the month matrix. `explore` takes `adults` and an optional `destinations` shortlist. The tool descriptions and server instructions ask Claude to hand the user the booking link. The CLI prints the same trips, the best marked `BEST`, each followed by its link.

**Refine** (the search page's chat box) runs `claude -p` once per message with the chat page's lock-down flags but no `--mcp-config` and no `--allowedTools`:

```text
claude -p --tools "" --strict-mcp-config --setting-sources "" --permission-mode default \
  --no-session-persistence --output-format json --json-schema <schema> [--model <claude_model>]
```

The result is one JSON object; the structured `{reply, changes}` answer is in its `structured_output` field. The prompt goes over stdin and the child starts from the same cleared environment as the chat page, with `kill_on_drop` and a 90-second timeout. `FLINDER_CLAUDE_BIN` overrides the binary for the chat page and refine alike, which the tests use to run a fake `claude`. The parser is tested against `crates/web/tests/fixtures/claude-refine.json`, a scrubbed recording.

**Chat page** runs the user's local `claude` CLI per message with:

```text
claude -p --tools "" --strict-mcp-config --mcp-config <home>/chat-mcp.json \
  --allowedTools "mcp__flinder__*" --permission-mode default --setting-sources "" \
  --no-session-persistence --output-format stream-json --verbose [--model <claude_model>]
```

No built-in tools, no other MCP servers and no user, project or local settings load, so scraped content cannot reach the user's other connectors or hooks. `chat-mcp.json` (mode 0600) points at the running `flinder` binary with `mcp`. Prompts go over stdin, never through a shell; earlier turns are sent as a plain transcript prefix. `--bare` is avoided because it skips the keychain and breaks subscription sign-in. The child starts from a cleared environment that keeps only `HOME`, `USER`, `LOGNAME`, `PATH`, `SHELL`, locale, `TMPDIR` and `TERM`, so an `ANTHROPIC_API_KEY`, an API proxy URL or a parent Claude Code session's variables cannot take precedence over the subscription login.

Each message is a background job on the same hub as web searches (`crates/web/src/jobs.rs`, generic over key and snapshot). The browser picks a random turn id and calls `start_chat`, which returns a job id; sending the same turn id again joins the running job instead of starting a second `claude`. The page polls `poll_chat` every second and stops the turn with `stop_chat`.

`claude` output is read line by line (`crates/web/src/chat_stream.rs`). Each JSON line becomes zero or more typed events: `system`/`init` (started), assistant `text` and `tool_use` blocks, user `tool_result` blocks (ok or error) and the final `result` (text, error flag, cost, duration). Anything else, such as `rate_limit_event`, is ignored. The parser is tested against `crates/web/tests/fixtures/claude-stream.jsonl`, a scrubbed recording from claude 2.1.300 with one flinder tool call. Without `--include-partial-messages` text arrives one block at a time, so the "partial" reply grows a paragraph at a time between tool calls.

Status carries the elapsed time, a phase (starting, thinking, running a tool, done, failed, stopped), the ordered activity list, the text so far, the final reply and any error. Each activity item has a plain label ("Exploring destinations"), the call (`flinder · explore · from home, 2026-12-19..2026-12-21 → 2027-01-02..2027-01-03`) and, once the tool returns, a short outcome (`✓ 15 results`, `✓ 3 date pairs`, a size, or `✗` with the error's first line). The page ticks an mm:ss timer locally every second between polls.

There is no overall deadline: a turn that keeps producing stream events runs as long as it needs, because a worldwide explore with live searches can take many minutes. The child is killed when any of these happens:

- no stream line for 10 minutes (`IDLE_TIMEOUT`); the error says how long it was quiet and what the last activity was;
- the user presses Stop;
- the page stops polling for 30 seconds (closed tab), via the hub's abandon sweep.

The child is spawned with `kill_on_drop`, so cancelling the job's task kills it. Finished turns stay readable for 10 minutes.

## Security

- Web binds to `127.0.0.1` only. No auth layer because nothing is network-exposed.
- Every request must carry a `Host` of `127.0.0.1:<port>` or `localhost:<port>` (blocks DNS rebinding), and non-GET requests with an `Origin` must come from that same local origin (blocks cross-site form posts that would otherwise drive the chat or change trips and preferences).
- Requests of any method whose `Sec-Fetch-Site` is `cross-site` or `same-site` are rejected, so another site cannot load `/search` or `/explore` and make flinder run live searches. `same-origin`, `none` (typed URL, bookmark) and a missing header (CLI clients) are allowed.
- The web UI assets come from `cargo leptos build` (`target/site`); `flinder serve` reads them from `LEPTOS_SITE_ROOT` or the checkout's `target/site`. `cargo leptos serve -- serve` runs the same binary with the `serve` subcommand.
- No `curl | bash`, no self-update. Install is `cargo install --path .`.
- Refine runs Claude with no tools and no MCP servers, so a reply can only change search fields, and every change passes the same validation as the form. The endpoint sits behind the same local-only and same-origin checks as the rest of the web app.
- `/mcp` (Streamable HTTP MCP) sits behind the same Host and Origin checks and also needs `Authorization: Bearer <mcp_token>`, or, with no token set, a direct loopback request with no proxy headers. See [remote-mcp.md](remote-mcp.md).
- Secrets only in `config.toml` (mode 0600).

## Testing

- Parser tests on recorded fixtures for each source.
- Unit tests for date expansion, red-eye detection, ranking, slot logic, alert dedupe, analytics.
- A live smoke test behind `--ignored` that hits Google once.
- CI: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`.

## Later phases

Hotels and cars as additional `FareSource` kinds; SerpApi and Duffel as optional sources; ntfy/Pushover alerts.
