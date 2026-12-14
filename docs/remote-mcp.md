# Remote MCP and the Claude Code plugin

Flinder's tools reach Claude three ways: the stdio server (`flinder mcp`), the same server over Streamable HTTP at `/mcp` on `flinder serve`, and a Claude Code plugin that points at `/mcp` and adds a skill.

## One server, two transports

`flinder_mcp::FlinderServer` holds every tool. `serve_stdio` runs it over stdin and stdout; `http_service` wraps it in rmcp's `StreamableHttpService`, which `flinder serve` mounts at `/mcp`. Tool definitions, descriptions and the server instructions are shared, so the transports cannot drift apart.

The HTTP service runs stateless (`legacy_session_mode: false`, `NeverSessionManager`) and answers with plain JSON instead of an SSE stream. No tool sends notifications or asks the client anything, so sessions would add state without adding anything. Without sessions, restarting the server (`flinder web restart`, `scripts/ship`) does not break connected clients. rmcp negotiates the protocol version, 2025-06-18 or later.

## Why a bearer token

- Claude Code sends static headers to HTTP MCP servers, and the plugin's `.mcp.json` fills them from environment variables. A bearer token is the simplest thing that works from any machine on the tailnet.
- The tailnet already decides who can reach the server. The token makes sure other devices on the tailnet, and other local processes, cannot drive Flinder (track and delete trips, change preferences, run live searches) just because they can reach the port.
- `flinder mcp-token` writes 32 random bytes (URL-safe base64) into `config.toml` with mode 0600, leaving other settings and comments alone. Running it again rotates the token. The server compares tokens in constant time.
- With no token set, `/mcp` only accepts loopback requests. Because `tailscale serve` proxies from loopback, "loopback" means the peer is a loopback address, the `Host` is `localhost`, `127.0.0.1` or `[::1]`, and the request has no proxy headers (`Forwarded`, `X-Forwarded-For`, `X-Forwarded-Host`, `X-Real-IP`, `Tailscale-User-Login`). Anything proxied gets 403 until a token is set.
- `/mcp` also sits behind the web app's existing Host and Origin checks, so it answers only on the local address or the configured `web_url` host.

## Why not public, and why not Funnel

The server stays on `127.0.0.1` and is reached through the existing tailnet-only `tailscale serve` proxy. Nothing here changes `tailscale serve` or `funnel`.

Custom connectors on claude.ai, Claude Desktop and the mobile apps connect [from Anthropic's cloud](https://support.claude.com/en/articles/11175166-getting-started-with-custom-connectors-using-remote-mcp), not from the user's device. The server must be reachable from the public internet over HTTPS on port 443, so a tailnet-only URL cannot work there. Connectors accept OAuth, an API key sent as `Authorization: Bearer`, or no sign-in.

Making Flinder public, for example with Tailscale Funnel, would expose live searches, trip edits and preference changes to the internet behind a single static secret, and it needs rate limiting and an audit trail first. That is future work.

## Plugin layout

```
.claude-plugin/marketplace.json   marketplace "flinder", one plugin with source ./plugin
plugin/.claude-plugin/plugin.json manifest
plugin/.mcp.json                  http server "flinder" at ${FLINDER_MCP_URL}, Authorization: Bearer ${FLINDER_MCP_TOKEN}
plugin/skills/flinder/SKILL.md    how to use the tools well
```

`FLINDER_MCP_URL` defaults to `http://127.0.0.1:3210/mcp`, so the plugin works on the Flinder Mac with no setup when no token is set. `FLINDER_MCP_TOKEN` defaults to empty. Environment variables were chosen over plugin `userConfig` so the same values also work for a hand-written `claude mcp add --transport http` entry and for scripts.

The skill repeats the server instructions as a workflow: date syntax, `list_trips` before `track_trip`, `update_trip` / `set_trip_active` / `delete_trip` instead of duplicates, `multi_city` for open-jaw trips, and always giving `booking_url` and explaining the effective-cost breakdown.
