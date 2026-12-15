# Using flinder with Claude

## Register the MCP server

```sh
claude mcp add --scope user flinder -- flinder mcp
```

If `flinder` is not on the PATH Claude uses, pass the absolute path (for example `~/.cargo/bin/flinder`).

From another machine on the tailnet, install the `flinder` Claude Code plugin instead: it connects to the HTTP endpoint at `/mcp` with a bearer token and adds a `flinder` skill. See "Remote MCP" and "Claude Code plugin" in the [README](../README.md) and [remote-mcp.md](remote-mcp.md).

## Tools

- `search_flights`: the best complete trips for given dates (both legs), ranked by effective cost, best first with `best: true`, each with a `booking_url` for Google's booking page. Takes optional `min_nights`, `times` (`{"outbound": {"depart": "12:00-"}, "ret": {"arrive": "-21:00"}}`, windows as `HH:MM-HH:MM` with either side optional; an arrival the next day fails a same-day `-HH:MM` bound) and `max_stops` (0-2, a hard per-leg limit that is never widened, unlike the `max_stops` preference).
- `flexible_dates`: accepts `min_nights` and `times` like `search_flights`; cheapest price, top option and `booking_url` for every departure and return combination, the best trip's pair first, plus `cheapest_days`: the cached Travelpayouts price per departure day for the searched months (can be days old and below live fares).
- `multi_city`: a trip with several stops, for example home to LAX for a few nights with family, then somewhere warm, then home. Legs go in order (`from` omitted or `home` means your home airports) and `stays` such as `{"at": "LAX", "nights": "2-4"}` derive the next leg's dates. Each leg takes optional `times` (`{"depart": "07:00-12:00", "arrive": "-22:00"}`), hard windows that filter that leg and are set as Google's Times filter in every multi-city search link. Two lists come back side by side: `one_ticket` (every leg on one airline; `booking_url` opens Google's multi-city booking page for exactly those flights as one ticket, priced by Google there) and `separate_tickets` (the best one-way per leg, summed price, one booking link per leg, and a warning that separate tickets are not protected if a leg is delayed).
- `explore`: cheapest destinations from your home airports, optionally under a maximum price, for `adults` passengers (1-9, default 1; live and cached prices are totals for the party, `max_price` is per person). Pass `destinations` to check a shortlist, for example warm places, in one call; listed places without a cached price are checked live. Each hit shows the live-checked `dates` and the cached trip's `cached_dates`.
- `track_trip`: track a new trip (optionally with `min_nights`, `times`, `cabin` and `max_stops`, kept for every scheduled check) so it is checked on schedule; returns the full created trip record. Its description tells Claude to check `list_trips` first and edit, pause or delete an existing trip rather than track a duplicate.
- `list_trips`: tracked trips with their full config and the best price from the latest check.
- `get_trip`: one trip's full config (route, dates, `min_nights`, `times`, `max_stops` (null follows the preference), party, cabin, target, alert settings, `active`) and its latest best price.
- `update_trip`: partial edit of a trip; only the fields passed change. `return` and `nights` replace each other, `one_way: true` drops both, `target_price: null` removes the target, and `max_stops: null` clears the trip's stop limit back to the preference. Changing the route, dates, party, cabin, times or `max_stops` deletes the trip's observations and sent-alert records (`history_reset: true`), since old prices no longer compare; a rename or target change keeps them. Returns the trip, the `changed` fields and `history_reset`.
- `set_trip_active`: pause (`active: false`) or resume trips. Paused trips skip scheduled checks and send no alerts, and keep their history.
- `delete_trip`: permanently delete trips with their observations and sent-alert records. Google's route price history is shared between trips and kept.
- `price_history`: merged daily price series and typical price band for a tracked trip.
- `insights`: best weekday to depart and to buy, lead-time curve, and whether the price is low, typical or high.
- `get_preferences`: read home airports and ranking preferences, including the bedtime rule.
- `set_preferences`: replace the saved preferences (validated before saving).

`set_trip_active` and `delete_trip` take `trip_id` or `trip_ids` and return a result per id (`updated` or `deleted`, `not_found`, `error`); a call where no id succeeds is a tool error. Every tool that takes a trip id errors on an unknown id.

Claude is told to give you the `booking_url` of each trip it recommends, so you can open the booking page and book in one click.

## Example prompts

- "Find me cheap places to go from NYC the weekend of Dec 4 +/- 1 day."
- "Somewhere warm for two adults, leaving Dec 19-21 and back Dec 31 to Jan 2."
- "Track JFK to LIS leaving Dec 20 back between Jan 2 and Jan 5."
- "Is the price on my Lisbon trip a good one right now?"
- "Make my Lisbon trips 1 person." (Claude uses `update_trip` with `adults: 1` on each, not new trips.)
- "Stop watching the LAX trips for now." (`set_trip_active` with `active: false`.)
- "Delete the duplicate Lisbon trips." (`delete_trip` with `trip_ids`.)
- "I hate red-eyes; update my preferences."
- "I want to be home by 10pm; set my bedtime to midnight."
- "Dec 21 to Jan 1, NYC to LAX, nothing before noon on Jan 1." (Claude passes `times` with a return departure window of `12:00-`.)
- "Dec 19 to Jan 2 for 2 adults: NYC to LAX for a few days with family, then somewhere warm, then home." (Claude uses `multi_city` with a stay at LAX.)
- "Can you give me a multi-city Google link with my preferred times as filters?" (Claude reads `get_preferences` times and passes them as each leg's `times`; `google_url` opens Google with the Times filter set per leg.)

## Web chat security model

The chat page in `flinder serve` shells out to the `claude` CLI with:

- `--tools ""`: no built-in tools (no shell, file, or web access).
- `--strict-mcp-config` with a generated `chat-mcp.json` (mode 0600) naming only `flinder mcp`.
- `--allowedTools "mcp__flinder__*"`: only flinder tools can run without a prompt.
- `--setting-sources ""`: user and project settings, hooks, and permissions are not loaded.
- `--no-session-persistence`: nothing is written to Claude's session history.

The server binds to `127.0.0.1` and rejects cross-site requests (by `Origin` and `Sec-Fetch-Site`). Optionally set `claude_model` in `config.toml`.

The child `claude` gets only `HOME`, `USER`, `LOGNAME`, `PATH`, `SHELL`, locale, `TMPDIR`, `TERM` and `CLAUDE_CONFIG_DIR`, so API keys and tokens in the server's environment are dropped and the chat uses a saved Claude login. By default that is the login in `~/.claude`. To use a different account, log it in under its own config directory (`CLAUDE_CONFIG_DIR=~/.claude-personal claude`, then `/login`) and set `claude_config_dir` to that absolute path in `config.toml`; it replaces any inherited `CLAUDE_CONFIG_DIR` for the chat page and search refine.
