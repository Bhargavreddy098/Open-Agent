# Hound capability audit — pinned 12.4.1 vs latest 13.2.0

> Source of truth: the provisioned package on disk
> (`%USERPROFILE%\.openagent\desktop\tools\hound\12.4.1\venv\Lib\site-packages\master_fetch`)
> and the PyPI metadata for both releases. Every row below was read from the
> v12.4.1 source, not from the upstream README or `main` branch.

## Versions

| Item | Pinned (shipped) | Latest stable on PyPI |
|---|---|---|
| Package | `hound-mcp==12.4.1` | `hound-mcp==13.2.0` |
| MCP SDK | `mcp==1.30.0` (v1 API) | `mcp>=2.1.1,<3` (v2 API, `mcp_types 2.3.0`) |
| Source repository | `github.com/dondai1234/master-fetch` tag `v12.4.1` commit `1dab81b7fc03721688cfb7775fc1222c7f9805ba` | `github.com/dondai44423/master-fetch` (same author email, repository moved) |
| Python | `>=3.11` | `>=3.11` |
| Wheel SHA-256 | `d3991ef05187671183aed1e8c5092a92258c42d0616b19d6652752b78f062f36` | n/a (not pinned) |
| License | MIT | MIT |

**Upgrade decision:** stay on 12.4.1. The 13.2.0 diff is a migration to the MCP v2
SDK (stateless `?stateless=true` transport, `server/discover`), XHR capture into the
`network` response envelope (`capture_xhr`, `capture_pattern`, `fold_captured`), and
incremental browser/fetcher/robots fixes. None of those is required for the
capabilities OpenAgent exposes, and the v2 migration would change Bifrost MCP
session behaviour without a capability payoff. 12.4.1 already ships every optional
extras group (`all` extra: `patchright`, `playwright`, `browserforge`,
`pdfplumber`, `pypdfium2`, `rapidocr`, `onnxruntime`).

## MCP tools exposed by Hound 12.4.1 (`_TOOL_DEFS` in `server.py`)

| Hound tool | Purpose | OpenAgent tool | Status |
|---|---|---|---|
| `mcp_smart_search` | Keyless multi-engine search, ranked and deduplicated | `web_search` | Integrated |
| `mcp_smart_fetch` | URL/PDF fetch, extraction, JS/browser escalation, bulk fetch | `web_fetch` | Integrated (HTTP by default, browser opt-in) |
| `mcp_smart_crawl` | Same-domain best-first crawl, sitemap map, selective crawl | `web_crawl` | Integrated (conservative limits) |
| `mcp_screenshot` | Browser screenshot as image content | none | **Disabled — security blocker** |
| `cache_clear` | Purge expired/all fetch cache entries | none | Internal only (not model-accessible) |
| `version` | Installed version and update check | none | Internal only (not model-accessible) |

`mcp_screenshot` is disabled because its implementation (`MasterFetchServer.screenshot`)
navigates an auto-managed browser session and exposes no `proxy` option, so its
navigation and subresources cannot be routed through OpenAgent's egress guard. The
capability is recorded in `GET /v1/web/capabilities` as a disabled capability with
that reason. Browser rendering of a page remains available through
`web_fetch(render="browser")`, which Hound routes through a one-off browser whose
context receives OpenAgent's proxy.

## Capability matrix

| Capability | 12.4.1 core | 12.4.1 extras (`documents`, `browser`) | Only in 13.2.0 | In OpenAgent |
|---|---|---|---|---|
| Keyless multi-engine search (ddg, brave, mojeek, yahoo, yandex, startpage, google, qwant) | yes | – | – | `web_search` |
| Source type, relevance score, engine consensus, fetch hint, related queries, rerank mode | yes | – | – | normalized fields |
| Filters: site, exclude_sites, freshness, page, language, region, location | yes | – | – | validated inputs |
| BYOK search providers (Serper, Tavily, Exa, Firecrawl, TinyFish) | yes, via env/keys file | – | – | Disabled (child env excludes `HOUND_SEARCH_*_KEYS`) |
| Search circuit breaker / partial results | yes (`engine_blocked`) | – | – | `partial` flag surfaced |
| HTTP fetch with browser fingerprint impersonation (primp) | yes | – | – | `web_fetch` default |
| HTML→Markdown / text / article / structured extraction, CSS selector, main-content extraction (trafilatura) | yes | – | – | `format`, `cssSelector` |
| Query-focused BM25 extraction (`focus`) | yes (local, no model) | – | – | `focus` |
| Pagination (`offset`, `next_offset`, `total_extracted_chars`) | yes | – | – | `offset` → `nextOffset` |
| Metadata (title, author, published time, description, site name), links and primary source, media URLs | yes | – | – | metadata, links, primarySource |
| Content classification (`page_type`, `source_type`, `is_official`, `is_stale`) | yes | – | – | normalized fields |
| Bulk fetch (`urls`) | yes (up to 100; capped to 4 by OpenAgent) | – | – | `urls` → per-URL results and failures |
| Browser rendering (patchright stealth browser) | no | yes (`patchright`, `playwright`, `browserforge` + managed Chromium) | – | `web_fetch(render="browser")` |
| XHR capture into `network` fragments | no | no | yes | Not available on 12.4.1 |
| PDF text/tables/layout (pdfplumber) | no | yes (`documents`) | – | `web_fetch` on PDF URLs |
| PDF outline / ToC (pypdfium2) and `pages` ranges | no | yes (`documents`) | – | `pdfPages`, `tableOfContents` |
| Scanned PDF / image-page OCR (pypdfium2 render + rapidocr ONNX models) | no | yes (`documents`) | – | automatic in Hound; `ocr` capability flag |
| Encrypted PDF passwords (`password`) | no | yes | – | Disabled (unsupported by policy) |
| Neural reranking (ONNX cross-encoder `ms-marco-MiniLM-L-6-v2`) | no | needs `onnxruntime` + `tokenizers`; downloads ~80 MB model from HuggingFace on first neural search | – | Disabled (`intelligence` profile not offered) |
| Website crawl (same-domain best-first, depth/pages/path filters, focus priority, content budget, deadline) | yes | – | – | `web_crawl` |
| Sitemap discovery (`sitemap=true|auto`) and `discover_only` URL map | yes | – | – | `sitemap`, `discoverOnly` |
| Selective crawl (`crawl_urls`) | yes | – | – | Not exposed (two-phase map then crawl covers it) |
| Fetch cache (SQLite, TTL) and `cache_clear` | yes | – | – | Cache used (300 s TTL); clearing is internal |
| Robots.txt compliance | yes, but its fetch bypasses the configured proxy | – | – | `respect_robots=false`; every request goes through the egress guard instead |
| Archive.org fallback on hard block | no active fetch path in 12.4.1 (the `source` / `archived_at` response fields exist and stay `live` / empty) | – | – | Not applicable |
| Interactive page actions (`actions`: click/fill/scroll) | browser tier | – | – | Disabled (explicit policy: no browser side effects) |
| Screenshots | browser tier | – | – | Disabled (unproxied session) |

## Security findings from the audit

1. `security.validate_url` blocks non-web schemes, embedded credentials, blocked
   hostnames, private/reserved ranges (including IPv4-mapped IPv6 and alt-IP
   notations like octal/hex/decimal), and known DNS-rebinding suffixes. It does
   **not** resolve hostnames to check their addresses, and redirects are followed
   by the HTTP client without re-validation. OpenAgent therefore does not rely on
   it: every enabled network path (HTTP fetch, bulk fetch, browser navigation and
   its subresources, crawl, sitemap) is routed through the sidecar egress guard,
   which resolves every hostname, validates every address, and connects only to a
   validated public IP literal (HTTP `CONNECT` tunnel).
2. Hound's robots.txt fetch (`robots._fetch_robots_txt`) builds its own client with
   no proxy. `respect_robots` stays `false` so no request leaves outside the guard.
3. `mcp_screenshot` has no proxy knob (finding above).
4. Hound's crawl proxy pool (`search_proxy.py`) falls back to a direct connection
   when every proxy is cooled. OpenAgent writes exactly one proxy (the guard) into
   Hound's isolated `runtime-home/.hound/search_proxies.json`; a cool-down would
   require an uncaught exception from `smart_fetch`, which is not reachable for the
   HTTP-only crawl tier OpenAgent pins. Residual risk is recorded in the final
   report.
5. License/redistribution: Hound is MIT; `rapidocr` bundles Apache-2.0 ONNX models
   and `patchright` downloads Chromium under its own licence. The neural reranker
   downloads a model at runtime, which is why the intelligence profile is not
   offered by the provisioner.
