# Phase 2, first step

**Do one thing first: the Diary MCP server, read-only, for one synthetic account.** It exercises every joint the
rest needs (server-derived scope, firewall allowance, tool policy, backups), on the data where a leak matters most.

## Step 1: `noevia-mcp-diary` (Rust, HTTP MCP)
- Runs beside the Diary service. Tools: `diary_search`, `diary_get_range`. No writes.
- Caller proof: `X-Noevia-MCP-Scope` (`nvs1.…`). The server holds `scope -> account` (written at provisioning time
  on DaServer), refuses unknown scopes, and signs `X-Cowork-Tenant-Assertion` itself. No tool argument names a user.
- Search failure returns an error, never an empty result (noevia#2979). Family-group mentions follow services#159.
- Wiring already prepared: `NOEVIA_HERMES_DIARY_MCP_URL` adds the block to the profile config, the scope stays in
  `.env`, and `NOEVIA_HERMES_ALLOW=ip:port` opens exactly that endpoint. `noevia_diary` is already on the
  web-off allowlist in `egress.rs`.
- Open point: a scope header is a bearer credential on whatever network carries it. The path from MS02 to the Diary
  service needs its own DaServer-side rule (and a decision on TLS) in the review.
- Done when: A's search returns only A's synthetic entries; a forged or missing scope is refused; the ~60-day
  synthetic needle-in-haystack suite passes through Hermes with per-stage scores.

## Then, in order
2. **Projects/RAG** `noevia_sources`: wraps the existing ingest, embed and rerank services; account and project
   filter applied server-side.
3. **Docling/OCR** `noevia_docling`: both already run on MS02, so no cross-host traffic. Inputs by reference inside
   the account workspace only.
4. **Connectors:** one MCP server per connector family; write tools always go through Hermes approvals.

## Routing (parallel track, after step 1)
- **noevia-router, `auto`, local first:** an OpenAI-compatible endpoint set as `NOEVIA_HERMES_MODEL_BASE_URL` with
  the model value `auto`. First cut routes local only and logs what it would have escalated. An unreadable model list
  or classifier error stays local; it never falls through to cloud. Model names come from settings.
- **noevia-ladder:** a Hermes delegation-provider plugin (no core edit). `route_task` picks the lowest tier that
  fits; `fallback_providers` is ordered bottom to top; cloud tiers only with API keys or an official sign-in program,
  skipped when near quota. Needs the delegation toolset, which Phase 1 leaves off, so it gets its own review.
- Gate: strict eval20 and tool-call validity no worse than local-only; report the share of turns served locally.
