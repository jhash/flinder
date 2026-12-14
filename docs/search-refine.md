# Time windows, minimum nights and refine chat

Status: implemented and folded into `design.md`; kept as the original design record.

## Problem

A best pick can leave JFK at 06:00 on Jan 1, right after New Year's Eve. The ranking has no idea of departure times, the search form cannot say "nothing before noon", and there is no way to tell flinder so in words. Return dates and a trip length cannot be combined either ("give either return or nights, not both").

## Time windows

```text
TimeWindow { after: Option<NaiveTime>, before: Option<NaiveTime> }   // after < before when both set
LegTimes   { depart: TimeWindow, arrive: TimeWindow }
TripTimes  { outbound: LegTimes, ret: LegTimes }
```

- **Local times:** a window compares against the segment's local clock as Google reports it: departure of the first segment, arrival of the last. No timezone database is needed.
- **Text form:** `HH:MM-HH:MM`, either side optional (`12:00-`, `-18:00`, `08:00-20:00`). An empty string is no window. Overnight windows (`after > before`) are rejected with a plain message.
- **Distance:** minutes outside a window are `after − t` when early or `t − before` when late, else 0. A leg's distance is the sum over its depart and arrive windows.

### Hard windows (search)

`SearchRequest.times: TripTimes` (serde default: no windows).

- **Stage 1:** outbounds outside `times.outbound` are dropped before the top `booking_candidates` are picked, so return lookups are spent on flights that qualify.
- **Stage 2:** returns outside `times.ret` are dropped before trips are scored.
- **Nothing fits:** if a stage drops every option, the 3 options closest to the window (smallest distance, then effective cost) are kept, each with a note such as "Outside your times: departs 06:00, 6h before 12:00", and the result carries the warning "No flights match your times; showing the closest". Stage 2 applies the same rule per outbound.
- **One way:** only `times.outbound` applies.

### Soft windows (preferences)

`Preferences.times: TripTimes` and `Preferences.early_late_per_hour: i64` (serde defaults below, so existing databases pick them up).

| Setting | Default |
|---|---|
| Outbound departs | after 07:00 |
| Return departs | after 07:00 |
| Arrivals | no window (bedtime already covers late arrivals) |
| Cost outside a window | $50 per hour, pro-rated by the minute, per traveller |

- `score` adds `times_cost` to `CostBreakdown` (label "times") with a note such as "Return departs 06:00, 1h before 07:00".
- Direction follows the existing `Direction`: a multi-city leg arriving home uses the return window, every other leg the outbound window.
- `for_party` scales `early_late_per_hour` like the other per-traveller amounts.
- Validation: windows parse as above, the cost is non-negative.
- The prefs form gets the same window widget as the search page plus a dollar input; the "why paying more can rank first" panel is unchanged.

## Minimum nights

`TripDates.min_nights: Option<u16>` (serde default `None`, 1–60).

- With `ReturnSpec::Dates`, pairs shorter than `min_nights` are skipped during expansion, before pruning and before any request.
- With `ReturnSpec::Length`, it raises `min_nights` of the range; a minimum above `max_nights` is an error.
- One way: rejected ("min nights needs a return").
- Text: `parse_trip_dates` takes it as a fourth optional argument; `trip_dates_text` appends "at least N nights".
- Stored with the dates JSON of tracked trips, so no migration is needed for it.

## Search page

- **Fields:** "Min nights" next to Nights. A collapsible "Times" panel holds four rows (Out departs, Out arrives, Return departs, Return arrives), each with optional after and before time inputs.
- **URL:** `min_nights`, `out_dep`, `out_arr`, `ret_dep`, `ret_arr` in the text form above, so links, reloads, "Search all" and "Track this" keep them. They are part of the single-flight job key.
- **Chips:** each active window or minimum shows above the results ("Return departs after 12:00 ✕"); ✕ clears it and searches again.
- **Tracking:** migration `0003_trip_times` adds a nullable `times_json` to trips; scheduled checks pass it into the search.
- **MCP:** `search_flights`, `flexible_dates` and `track_trip` take optional `min_nights` and `times` (`{"outbound": {"depart": "12:00-"}, ...}`).

## Refine chat

A "Refine" box under the search results takes a message and asks Claude to change the search.

1. The page calls `refine_search(job_id, form, thread, message)`.
2. The server runs `claude -p` with the chat page's lock-down flags but no MCP config and no tools, `--output-format json` and `--json-schema` for `{reply: string, changes: {from?, to?, depart?, ret?, nights?, min_nights?, adults?, children?, infants?, out_dep?, out_arr?, ret_dep?, ret_arr?}}`. Values use the URL text forms; an empty string clears a field. The prompt holds today's date, the form, the saved preferences, the top 5 rows of the job's latest snapshot (dates, both legs with times, price, effective cost, breakdown) and the thread.
3. The server applies the changes to the form and validates the result exactly as `start_search` would (`search_request`). A failure goes back as an error message in the thread and nothing changes.
4. The page writes the new form to the URL; the existing watcher starts the search. Claude's reply is added to the thread with a list of what changed ("Return departs: after 12:00").
5. No changes means a plain answer, such as why a trip ranked first.

- **Thread:** browser memory only, sent whole each turn, capped at the last 10 messages. Submitting the form clears it.
- **Timeout:** 90 seconds, then "Claude did not answer in time". The child is `kill_on_drop`.
- **Dig deeper:** opens `/chat?draft=…` with a prompt holding the search and the thread (capped at 4,000 characters), filled in but not sent. `/chat` learns the `draft` parameter.
- **Model:** `claude_model` from config, as on the chat page.
- **Security:** no tools and no MCP servers, so a reply can only change search fields, and every change passes the same validation as the form. The endpoint sits behind the existing local-only and same-origin checks.

## Testing

- Core: window parsing (bounds, overnight rejected), distance, hard filter with the closest-3 fallback in both stages, soft cost and note, party scaling, multi-city direction, min nights with both return kinds and its errors.
- Web: query round trip of the new fields, job key includes them, applying and validating changes (bad time, bad date, unknown field), prompt builder content, structured-output parsing from a recorded `claude --output-format json` fixture.
- `refine_search` runs against a fake `claude` script that prints a fixed JSON result.
- Store: migration `0003` on an existing database, trips without `times_json` load with no windows.
- Live: the NYC to LAX Dec 21 to Jan 1 search, then "we'll be out for NYE, nothing before noon on Jan 1", checked on 3210 with screenshots.
