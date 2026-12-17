---
name: flinder
description: Find, compare, book and track flights with the Flinder MCP tools (search_flights, flexible_dates, multi_city, explore, track_trip, update_trip, set_trip_active, delete_trip, price_history, insights, preferences). Use when the user asks about flights, airfare, cheapest dates, where to go, open-jaw or multi-stop trips, or watching, changing, pausing or removing price alerts.
---

# Flinder

Flinder searches Google Flights for the user's home airports, ranks trips by their saved preferences, and tracks trips on a schedule with price-drop alerts. All tools come from the `flinder` MCP server.

## Inputs

- **Dates**: `YYYY-MM-DD`; a range `a..b` (at most 366 days); or flex `date~N` for plus or minus N days (N at most 30). Dates run from yesterday to two years out. Example: `2027-03-14~2`.
- **Return vs nights**: pass `return` (a date spec) or `nights` (`7` or `5-8`, 1 to 60), never both. Omit both for one way. `min_nights` (1-60) drops shorter trips and needs a return or nights.
- **Times**: hard windows `HH:MM-HH:MM`, either side optional (`12:00-`, `-21:00`). Trip tools take `{"outbound": {"depart": "...", "arrive": "..."}, "ret": {...}}`; `multi_city` takes `times` per leg. Flights outside are dropped unless none fit, in which case the closest come back with an "Outside your times" note.
- **Airports**: IATA codes. Omit `from` to use the user's home airports.
- **Party**: `adults` (1-9) and `children` (2-11 years). Omitted counts use the saved defaults from `get_preferences`.
- **Cabin**: `economy` (default), `premium_economy`, `business`, `first`.

## Picking the tool

| The user wants | Tool |
| --- | --- |
| Best trips for known dates | `search_flights` |
| Cheapest days in a window | `flexible_dates` (also returns `cheapest_days` from cache) |
| Several cities, open jaw, a stop with family on the way | `multi_city` |
| Ideas for where to go, or a shortlist ("somewhere warm") | `explore`, with `destinations` for a shortlist |
| Watch a NEW trip for price drops | `list_trips`, then `track_trip` only if nothing matches |
| Change dates, route, party, cabin, times, target or name | `update_trip` |
| Stop watching, pause, mute, resume | `set_trip_active` |
| Remove, delete, clean up duplicates | `delete_trip` |
| Is now a good time to buy? | `price_history`, `insights` |
| Ranking rules, home airports, default party | `get_preferences`, `set_preferences` |

## Tracked trips

1. Always call `list_trips` before `track_trip`. If a trip with the same route and overlapping dates exists, edit it with `update_trip` instead of tracking a duplicate.
2. `update_trip` changes only the fields passed. `return` and `nights` replace each other, `one_way: true` drops both, `target_price: null` removes the target. `max_stops` (0-2) sets the trip's own stop limit per leg and `max_stops: null` clears it back to the user's preference. Changing the route, dates, party, cabin, times or max_stops deletes the trip's old observations (`history_reset: true`); say so. Renames and target changes keep history.
3. "Stop watching" means `set_trip_active` with `active: false`; it keeps history and can be resumed. Use `delete_trip` only when the user says remove or delete, since it cannot be undone. Both take `trip_ids` for several trips in one call and report a status per id.
4. `get_trip` shows exactly what a trip watches; use it to confirm before changing one.
5. `target_price` is the alert threshold for the whole party's total.
6. Stops: `max_stops` on `search_flights`, `track_trip` or `update_trip` is a hard limit per leg (0 nonstop, 1, or 2) that is never widened; if nothing fits, results are empty with a warning. Without it the user's `max_stops` preference applies, and when nothing fits that the search shows flights with more stops and warns (never under strict preferences, see 7). Use a trip limit when the user says something like "no more than one stop on this trip".
7. Strict preferences: when `get_preferences` shows `strict: true`, flights that land past the bedtime cutoff, miss a `times` window or exceed the `max_stops` preference are hidden rather than ranked lower, and the stop limit never widens. Empty results then mean nothing fits the rules; say so and offer a one-off search with looser `times` or `max_stops` instead of turning strict off. Change it with `set_preferences` only when the user asks to hide (or show again) flights that break their rules.

## Multi-city

Give `legs` in travel order (2 to 6); `from` omitted or `home` means the home airports, and up to 3 comma-separated airports per end. Only the first leg needs `depart`; `stays` such as `[{"at": "LAX", "nights": "2-4"}]` derive the later legs' dates. Example, home to LAX for family, then Cancun, then home:

```json
{"legs": [{"to": "LAX", "depart": "2027-02-12"}, {"from": "LAX", "to": "CUN"}, {"from": "CUN", "to": "home"}],
 "stays": [{"at": "LAX", "nights": "3-4"}, {"at": "CUN", "nights": "5"}]}
```

Show both lists side by side: `one_ticket` (one airline; `price` is null because Google prices it on the booking page, with `separate_tickets_price` for comparison) and `separate_tickets` (one booking link per leg). Repeat the warning that separate tickets are not protected if a leg is delayed.

## Presenting results

- **Always give the `booking_url`** of every trip you recommend, as a link, so the user can book in one click. For separate tickets give each leg's link. If `complete` is false, say the link opens with only the outbound chosen. `google_url` / `search_url` list all flights on the route.
- **Explain the cost breakdown.** Results are ranked by `cost.effective`, not price: `effective = price + time_cost + stop_cost + airport_cost + red_eye_cost + late_cost + times_cost + airline_bonus` (the bonus is usually negative). Say why the best pick wins, for example "$40 more than the cheapest but 3 hours shorter, worth $60 at your time value". `reason` names the two largest adjustments and `cost.notes` has details such as late arrivals.
- **Prices** are USD whole dollars and totals for the whole party; quote `per_person` too when there is more than one traveller. `explore` takes `max_price` per person, and its cached Travelpayouts prices (`cached_price`, `cheapest_days`) can be days old: treat them as hints, not quotes.
- Mention warnings and errors that come back (failed date pairs, times that could not be met).
- Keep it short: a few top options with price, per person, times, stops, the effective-cost reason and the link.
