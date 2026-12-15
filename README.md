# flinder

A local flight price tracker for macOS. It searches flexible dates, tracks trips on a schedule, alerts you to drops, and ranks options by effective cost (price plus the value of your time, stops, airline, red-eye and arrive-before-bedtime preferences). The best trips link straight to Google's booking page for that exact itinerary. Everything runs on your machine: a Rust CLI, a local web UI, and an MCP server so Claude can drive it.

Design and rationale: [docs/design.md](docs/design.md).

Flinder is an unofficial, personal-use tool. It is not affiliated with Google, Travelpayouts or Anthropic, and it can break whenever Google changes its pages.

## Terms of service

Flinder reads Google Flights pages. [Google's Terms of Service](https://policies.google.com/terms) don't permit automated access, so you run it at your own risk, for your own personal use. Don't republish or resell the fares it finds. Flinder never books anything: booking happens on Google or the airline.

Everything runs locally on your own machine. Google sees requests from your own IP, Travelpayouts calls use your own token, and the web chat runs your own local Claude Code login (`claude`). Anthropic's terms don't allow that login to be shared or used to serve other people, so keep the web UI and `/mcp` to yourself and don't expose them to the public internet.

## Data sources

| Source | Notes |
| --- | --- |
| Google Flights | Unofficial endpoint. Personal use only; it can break or rate-limit without notice. Google's calendar RPC needs BotGuard, so it is not used. |
| Travelpayouts | Official API, optional (needs a token). Prices are cached and ran 8-16% below live Google fares in testing, so flinder uses them to choose which dates and destinations to check live, never as quotes. |

## Install

```sh
cargo leptos build --release
cargo install --path crates/flinder
flinder install-assets
```

`flinder install-assets` copies the built web assets (`target/site` by default, or `--from <dir>`) into the flinder data directory so `flinder serve` works from anywhere.

Price alert notifications come from a small `Flinder.app` helper, which groups them per trip and opens the trip page when clicked:

```sh
scripts/notifier
```

It builds the helper with the Xcode command line tools, installs it to `~/Applications/Flinder.app` and asks macOS for permission, then posts a test notification. Click Allow when the prompt appears. macOS asks only once, so if Flinder ends up not allowed, turn it on in System Settings > Notifications > Flinder.

Clicking an alert opens that trip's page on the local server, `http://localhost:<port>/trips/<id>`, whatever `web_url` is set to.

If alerts show up as "Script Editor" and clicking them opens Script Editor, Flinder.app is missing or not allowed to notify, and alerts are going through the `osascript` fallback so they are not lost. `flinder check` logs a warning with the helper's error when that happens. To find out which path is in use:

```sh
flinder notify-test
```

It sends a test notification that opens the trips page (`http://localhost:<port>/`) and prints `delivered by: Flinder.app`, or `delivered by: osascript fallback` with the helper's error and the fix, exiting 1. The fix is to turn on Flinder in System Settings > Notifications, or run `scripts/notifier` if Flinder.app is not installed.

Data lives in `~/Library/Application Support/flinder/` (override with `FLINDER_HOME`).

## Configure

Optional. Create `~/Library/Application Support/flinder/config.toml`:

```toml
travelpayouts_token = "..."
port = 3210
claude_model = "sonnet"
claude_config_dir = "/Users/me/.claude-work"  # Claude login the web chat uses
booking_candidates = 4  # outbound flights per search that look up return flights
top_trips = 5           # complete trips kept, each with a booking link
web_url = "https://example.ts.net:8447"  # extra address the web UI is reached at, such as tailscale serve
mcp_token = "..."       # bearer token for the HTTP MCP endpoint; set with `flinder mcp-token`
```

Set `web_url` when the web UI is also reached through a proxy, such as `tailscale serve`, so the server accepts requests for that host. Notification links do not use it; they always open `http://localhost:<port>`.

```sh
chmod 600 ~/Library/Application\ Support/flinder/config.toml
```

## CLI quick start

Dates accept a single day (`2026-12-20`), a range (`2026-12-18..2026-12-22`), or a day with flex (`2026-12-04~1`). Trip length uses `--nights 3-5`.

```sh
flinder search JFK LIS --depart 2026-12-20 --return 2027-01-02..2027-01-05
flinder search JFK LIS --depart 2026-12-20 --nights 7 --adults 2 --children 1
flinder explore --depart 2026-12-04~1 --nights 2-3 --max-price 300 --adults 2
flinder track LIS --from JFK --depart 2026-12-20 --nights 10-14 --target 500
flinder track BUR --depart 2027-04-22 --return 2027-04-29 --max-stops 1
flinder list
flinder history 1
flinder prefs
flinder prefs set bedtime 22:30
```

Searches, explore and tracked trips use your default party (`flinder prefs set adults 2`, starting at 1 adult) unless you pass `--adults`/`--children`; live prices are totals for the whole party, shown with the per-person figure, and every Google link opens for the same passengers. Cached Travelpayouts prices are per adult.

`--max-stops 0|1|2` on `flinder search` or `flinder track` is a hard limit on stops per leg for that search or trip. Without it the `max_stops` preference applies, and when nothing fits that preference the search widens to more stops with a warning; an explicit limit never widens, so it can come back empty. `flinder list` shows each trip's limit (`prefs` when it follows the preference).

`flinder search` prints the top trips, the best marked `BEST`, each with both legs and a `Book` link to Google's booking page for that trip (`--json` includes `booking_url`). From home, a round trip costs one Google request per date pair (the New York home asks for all three airports at once) plus up to `booking_candidates` return lookups. With Travelpayouts configured, wide date ranges are pruned to the 12 most promising pairs using cached round-trip prices or the sum of cached one-way prices for each leg.

`flinder explore` checks cached trips that leave inside your window even when their cached return differs, live on your requested dates closest to them. It shows which cached trip a price came from.

### Multi-city

```sh
flinder multi --leg home-LAX@2026-12-19 --leg LAX-HNL --leg HNL-home --stay LAX=2-4 --stay HNL=9-10 --adults 2
```

Each `--leg` is `FROM-TO@DATES` (`home` for your home airports; later legs may drop the date when a `--stay` at their origin sets it). The report lists one-ticket picks (every leg on one airline, with a link to Google's multi-city booking page for those flights, which Google prices) and separate one-way tickets per leg with their total, a booking link per leg and a warning that separate tickets are not protected if a leg is delayed. Legs on separate tickets must leave from the airport the previous leg landed at, on a later day and at least `separate_ticket_buffer` hours later (default 12; `flinder prefs set separate_ticket_buffer 6`). Up to 3 airports per stop, and a stay counts nights from the day the previous leg lands. A search makes at most 24 Google requests (`--max-requests`), spreading the dates evenly when there are more combinations. The web UI has the same search at `/multi`, and Claude uses the `multi_city` tool.

Ranking includes an arrive-before-bedtime rule: by default each leg should land by 21:00 home time (bedtime 23:00 minus a 120-minute buffer), and later arrivals cost $75 per hour. Change it with `bedtime`, `bedtime_buffer` and `late_arrival` (0 turns it off).

## Scheduling

```sh
flinder schedule install
```

Installs an hourly launchd job that checks tracked trips. Checks run in two slots, morning (06:00 to 11:59) and evening (18:00 to 23:59), once per slot per day. Use `flinder schedule status` and `flinder schedule uninstall` to inspect or remove it, and `flinder check --force` to run on demand.

## Web UI

```sh
flinder web install
```

Installs a launchd agent (`com.jhash.flinder.web`) that keeps `flinder serve` running on http://127.0.0.1:3210 from login on, restarting it if it exits. Logs go to `logs/web.log` in the data directory. `flinder web status`, `flinder web restart` and `flinder web uninstall` manage it; `flinder serve` still runs it in the foreground. The server binds to localhost only.

### Developing

```sh
scripts/dev
```

Runs `cargo leptos watch` on http://127.0.0.1:3217 (`FLINDER_DEV_PORT` to change it): Rust edits rebuild and restart the server, CSS edits apply in place, and the open page reloads itself. It uses your normal data directory; set `FLINDER_HOME` to try changes against a scratch copy. Extra arguments pass through to `cargo leptos watch`.

```sh
scripts/ship
```

Builds a release, installs the binary and web assets, and restarts the 3210 agent (installing it the first time). 3210 only changes when you ship.

Pick adults, children and lap infants under Travellers on the search form; the choice stays in the URL, so reloads and shared links keep it. Web searches run in the background and fill in as each date pair finishes, then choose return flights. The best option sits in a "Best pick" card with a Book button, and every row links to its own flight ("Book", or "Pick return" when only the outbound is known); "All flights on Google" opens the route search. Flexible searches cover the 6 most promising date pairs first; use "Search all" on the results to cover the full range (the CLI and Claude tools always search the full range). With Travelpayouts configured, a "Cheapest days" calendar shows the cached cheapest one-way price per adult for each departure day of the searched months, with your days outlined.

## Claude

```sh
claude mcp add --scope user flinder -- flinder mcp
```

Then just ask Claude to find or track flights. The web UI chat runs the `claude` CLI with built-in tools disabled and only the flinder tools allowed. See [docs/claude.md](docs/claude.md).

While a chat reply is in progress the page shows a running timer, each flinder tool call as it happens (for example "Exploring destinations" and then "✓ 15 results") and the text written so far. Enter sends; Shift+Enter starts a new line. Stop cancels the turn. A turn has no time limit while Claude is still working; it is cancelled only if Claude goes 10 minutes without any output, or if you close the page.

### Remote MCP

`flinder serve` (and so the `flinder web` agent) also serves the same tools over [Streamable HTTP](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports#streamable-http) at `/mcp`, for example `http://127.0.0.1:3210/mcp`, or `https://example.ts.net:8447/mcp` through the existing `tailscale serve` proxy.

```sh
flinder mcp-token     # prints a new random token and saves it as mcp_token in config.toml
flinder web restart   # the server reads the token at startup
```

With `mcp_token` set, every request to `/mcp` must send `Authorization: Bearer <token>`. Without it, `/mcp` answers only direct loopback requests and refuses anything that came through a proxy such as `tailscale serve`. Running `flinder mcp-token` again replaces the token. The endpoint is not public; see [docs/remote-mcp.md](docs/remote-mcp.md).

### Claude Code plugin

The repo is also a Claude Code plugin marketplace. The `flinder` plugin connects Claude Code to a Flinder server's `/mcp` endpoint and adds a `flinder` skill that teaches Claude the date syntax, when to edit instead of re-tracking a trip, multi-city trips, and to always give booking links and explain the cost breakdown.

On any machine on the tailnet, set where the server is and its token (for example in your shell profile), then install:

```sh
export FLINDER_MCP_URL="https://example.ts.net:8447/mcp"   # defaults to http://127.0.0.1:3210/mcp
export FLINDER_MCP_TOKEN="<output of flinder mcp-token>"
```

```text
/plugin marketplace add jhash/flinder
/plugin install flinder@flinder
```

Or in one step on Claude Code 2.1.275 or later: `/plugin install flinder --marketplace jhash/flinder`. From a shell: `claude plugin marketplace add jhash/flinder` and `claude plugin install flinder@flinder`. If a machine also has the stdio server from `claude mcp add`, remove one of the two so the tools aren't listed twice.

## No-install link skill

[`skills/google-flights-link`](skills/google-flights-link/SKILL.md) is a standalone [Agent Skill](https://agentskills.io/specification) for assistants without Flinder. It turns a trip request into an exact Google Flights search link (one way, round trip or multi-city, whole-city searches like NYC, travellers, cabin, stops and time windows) with a dependency-free Python script that runs offline, encoded exactly like Flinder's own links. It never fetches Google from a server: the person clicks the link and sees Google's results themselves, or, for real prices, the assistant uses Flinder if it is installed (MCP tools or `flinder search --json`) and otherwise reads the top results in a browser it drives for the person. See [docs/link-skill.md](docs/link-skill.md).

- Claude Code: `/plugin install google-flights-link --marketplace jhash/flinder` (or `/plugin marketplace add jhash/flinder`, then `/plugin install google-flights-link@flinder`).
- claude.ai: run `scripts/package-skill`, which writes `target/google-flights-link.zip`, then upload the zip under [Customize > Skills](https://claude.ai/customize/skills) (code execution must be on in Settings > Capabilities).
- Other tools that support Agent Skills: copy the `skills/google-flights-link` folder into the tool's skills directory, for example `~/.agents/skills/` for [Codex](https://learn.chatgpt.com/docs/build-skills).

## License

[MIT](LICENSE)
