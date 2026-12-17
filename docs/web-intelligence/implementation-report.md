# Web intelligence expansion — implementation report

> Scope of this pass: Hound capability audit, expanded `web_search` / `web_fetch`,
> new `web_crawl`, managed profile provisioning (`documents`, `browser`), egress
> routing for crawl/sitemap and browser navigation, sidecar capability status,
> desktop presentation for the new tools, and a live Settings → Web & Research page.
> The audit itself is in [hound-capability-matrix.md](hound-capability-matrix.md).

## 1. Pinned versions

| Component | Version | Notes |
|---|---|---|
| Hound MCP | `12.4.1` | Kept. Latest stable is `13.2.0` (MCP SDK v2 + XHR capture); not required, not upgraded. |
| MCP SDK pin | `1.30.0` | Unchanged. |
| Bifrost | `2.6.0` | Unchanged. |

## 2. Implemented built-in capabilities

| OpenAgent tool | Hound MCP tool | What works now |
|---|---|---|
| `web_search` | `mcp_smart_search` | Keyless multi-engine search with `site`, `excludeSites`, `freshness`, `page`, `language`, `region`, `location`; returns `sourceType`, `consensus`, `relevance`, `fetchHint`, `relatedQueries`, `ranking`; partial results flagged. |
| `web_fetch` | `mcp_smart_fetch` | HTTP-first Markdown/text/article/structured extraction; `cssSelector`; `focus`; `offset` → `nextOffset` pagination; `includeLinks` → `links`/`primarySource`; PDFs (`pdfPages`, `tableOfContents`, `qualityScore` when the `documents` profile is installed); `render="browser"` opt-in JS rendering through the proxied stealth browser; bulk `urls` (up to 4) with per-URL results and failures. |
| `web_crawl` | `mcp_smart_crawl` | Same-host crawl with `maxPages` 1–10 (default 5), `maxDepth` 0–2 (default 1), `pathInclude`/`pathExclude`, `focus`, `discoverOnly`, `sitemap` (`off`/`auto`/`only`), `maxTotalCharacters` budget (2k–60k, default 20k), 45 s deadline, concurrency 2, one crawl at a time, HTTP fetch tier only. |
| `web_screenshot` | `mcp_screenshot` | **Not exposed.** Hound's screenshot path opens a browser with no proxy option, so it cannot be egress-guarded. Reported as disabled by `GET /v1/web/capabilities`. |
| (internal) | `cache_clear`, `version` | Stay behind the Bifrost allowlist; never model-accessible. |

## 3. Profiles and provisioning

`bun run provision:hound [--profile documents] [--profile browser] [--force]`

| Profile | Contents | Lockfile |
|---|---|---|
| `core` | Base Hound runtime | `integrations/hound/requirements.lock.txt` |
| `documents` | `pdfplumber`, `pypdfium2`, `rapidocr`, `onnxruntime` (+ deps) | `integrations/hound/requirements.documents.lock.txt` |
| `browser` | `patchright`, `playwright`, `browserforge` + managed Chromium | `integrations/hound/requirements.browser.lock.txt` |

- Profile locks are compiled with `uv pip compile --universal --generate-hashes --python-version 3.11 -c requirements.lock.txt` so shared packages keep the base pins; installed with `pip --require-hashes --no-deps`.
- Chromium installs into `runtime-home/AppData/Local/ms-playwright`, the same directory Hound resolves from its isolated `LOCALAPPDATA`/`HOME`.
- The manifest records `profiles`; the Rust host validates the names and forwards `OPENAGENT_HOUND_HOME` + `OPENAGENT_HOUND_PROFILES` to the sidecar.
- Repeat runs install only missing profiles; `--force` rebuilds.
- `intelligence` is deliberately **not** offered: Hound's neural reranker downloads an 80 MB ONNX model from HuggingFace at first use rather than at provisioning time. Search keeps its consensus ranking fallback. No required capability depends on it.

## 4. Ownership boundaries (unchanged shape, extended contracts)

- **Rust host** (`platform/hound.rs`): manifest validation now includes profiles; still owns provisioning resolution, env isolation, lifecycle, shutdown.
- **Sidecar** (`apps/sidecar/src/web/**`): input validation, Hound argument mapping, response normalization, limits, cancellation, egress proxy routing, capability status. New: `capabilities.ts`, `hound/proxy-config.ts`.
- **Bifrost**: MCP client allowlist is now `mcp_smart_search`, `mcp_smart_fetch`, `mcp_smart_crawl`; tool execution timeout 35 s → 70 s; virtual-key grant matches.
- **Hound**: all extraction, crawling, browser work, PDF/OCR.

## 5. Tool contracts and MCP mapping

See `apps/sidecar/src/web/schemas.ts` for the full JSON schemas. Mapping highlights:

| OpenAgent argument | Hound argument |
|---|---|
| `web_search.excludeSites` / `location` | `options.exclude_sites` / `options.location` |
| `web_fetch.format` | `extraction_type` |
| `web_fetch.cssSelector` / `focus` / `offset` / `pdfPages` | `css_selector` / `focus` / `offset` / `pages` |
| `web_fetch.render="browser"` | `force_fetcher: "stealthy"`, `cache_ttl: 0`, same proxy |
| `web_fetch.urls` | `urls` (bulk) |
| `web_crawl.*` | `smart_crawl` top-level + `options` (`max_pages`, `max_depth`, `path_include`, `path_exclude`, `max_total_chars`, `sitemap`, `deadline_ms`, …) |

Every fetch and crawl carries `options.proxy` (or the proxy config file) and
`respect_robots: false`.

## 6. Security verification results

| Attack surface | Control | Evidence |
|---|---|---|
| HTTP fetch, bulk fetch, redirects | Egress guard CONNECT proxy per request; private/loopback/metadata/IPv4-mapped IPv6 rejected at connect time | `web-hound.live` + smoke run: `localtest.me` → proxy CONNECT 403, 11 blocked |
| Browser navigation + subresources | Hound stealthy browser created with `options.proxy` from the guard | Live smoke: `fetcher_used=stealthy`, `content_ok=true` through the guard |
| Crawl + sitemap | Guard URL written to `runtime-home/.hound/search_proxies.json` before tools register; crawl pinned to HTTP tier | Live smoke crawl through guard; `proxy-config` unit tests |
| robots.txt | Kept off so no unproxied fetch exists | Code + tests |
| Screenshot | Disabled (no proxy knob in Hound) | `/v1/web/capabilities` `disabled` entry + test |
| Credentials in URLs / schemes | Validation rejects non-https, credentials, whitespace | `web-contracts.test.ts` |
| Password-protected PDFs / browser actions / local files | Not exposed in any schema; unknown fields rejected | `web-contracts.test.ts` (unknown field rejections) |
| Child environment | Allowlisted; no provider keys, guard token only via request params/config | `platform/hound.rs` tests |
| Untrusted content | Tool descriptions and UI treat page content as external data; errors are genericized | `web-tools.test.ts` |

Known residual risk: Hound's crawl proxy pool falls back to a direct connection
when its only proxy cools down, which requires `smart_fetch` to raise an uncaught
exception. OpenAgent pins `force_fetcher="http"`, where `smart_fetch` returns a
bounded error model instead of raising, so the cool-down path is not reachable on
enabled flows. If a future Hound upgrade changes that, crawl must be re-reviewed.

## 7. Resource and performance measurements (this host)

| Item | Value |
|---|---|
| `core` venv | 124 MiB |
| `core` + `documents` venv | 422 MiB |
| `core` + `documents` + `browser` (venv 673 MiB + browsers 719 MiB) | 1 366 MiB |
| HTTP fetch `example.com` | 0.41 s |
| PDF fetch (`pdf-test.pdf`) | 2.74 s cold (imports + pdfplumber) |
| Chromium launch (isolated runtime home) | verified: page title + text read from `set_content` |
| Crawl depth 0 `example.com` | 1 page |
| Concurrent limits | search/fetch 2, crawl 1, crawl fan-out 2, bulk URLs 4 |

| Hound cold start to accepting TCP (12.4.1, core+documents+browser) | 3.2 s |
| Hound idle process-tree working set (same profiles, measured with PowerShell `WorkingSetSize`) | 73.9 MiB |

Live end-to-end latency through a Kiri-hosted pinned Bifrost container and
registered Hound (single samples, network-dependent; measured from a sidecar
script, not the packaged desktop):

| Tool call | Cold | Warm (Hound cache) |
|---|---|---|
| `web_search` | 3.6 s on the second attempt; first attempt failed after 5.2 s with a provider error | 14 ms |
| `web_fetch` HTTP (`example.com`, uncached) | 8.9 s | 18 ms |
| `web_fetch` browser render (`render="browser"`, uncached) | 8.1 s | 7.5 s (browser bypasses cache) |
| `web_crawl` (`discoverOnly`) | 0.4 s | 25 ms on a rerun |
| `web_fetch` blocked destination (`localtest.me`) | 3.0–3.3 s, rejected by the egress guard | 3.1 s |

One cold `web_search` call failed once through Bifrost and succeeded on retry;
the live Hound-through-Bifrost test also passed, so this looks like keyless
engine variance rather than a deterministic failure, but it is unconfirmed.
`web_fetch` on the `w3.org` dummy PDF URL failed both runs; PDF extraction itself
was verified earlier with a local public PDF (quality 1.0, 2.7 s).

Not measured: browser memory during rendering, desktop-managed latency in the
packaged app.

## 8. Tests run

| Command | Result |
|---|---|
| `bun test apps/sidecar/test/web-*.test.ts apps/sidecar/test/documents.test.ts apps/sidecar/test/sidecar.test.ts apps/sidecar/test/agent.test.ts` | 87 pass, 0 fail |
| `bun run typecheck` | clean |
| `bun run lint` (lint + skills + arch) | pass (`fatal=0 advisory=2`, pre-existing cycles) |
| `cargo test --locked -j 1` (desktop, `-j 1` required: parallel build hits a pre-existing gpui-kit rlib race) | 60 lib + 135 integration tests pass across 18 targets, 1 ignored by default |
| `OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --test gateway_container -- --ignored --test-threads=1` (Kiri, pinned `maximhq/bifrost@sha256:5968d007…`) | 1 pass (28.8 s): managed Bifrost container lifecycle and ownership |
| `bun test ./apps/sidecar/test/sandbox.kiri.integration.ts` (Kiri, pinned `alpine@sha256:69447917…`) | 11 pass, 0 fail (27.3 s): mounts, isolation, expiry, timeout/removal, fail-closed |
| `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1 bun test ./apps/sidecar/test/bifrost-acceptance.live.test.ts` (Kiri, pinned Bifrost image) | 1 pass (26.6 s): lifecycle, cancellation, restart, rotation, crash recovery, cleanup, Freehand bridge |
| `cargo clippy --locked --all-targets -j 1 -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |
| `bun test` (full) | 324 pass; 2 environment failures: `bifrost-tools.test.ts` needs a live Bifrost (`ECONNREFUSED`), `scripts/skills` test times out under full-suite load but passes alone |
| Live Hound smoke through the real egress guard | crawl, PDF, OCR fallback, browser render, blocked destination all verified (ad-hoc script, output in capability matrix / README) |
| `OPENAGENT_RUN_HOUND_LIVE_TESTS=1 bun test ./apps/sidecar/test/web-hound.live.test.ts` against a Kiri-hosted pinned Bifrost container | 1 pass (24.3 s): MCP allowlist `mcp_smart_search`/`mcp_smart_fetch`/`mcp_smart_crawl`, hidden-tool 403, virtual key, live search, fetch, crawl, blocked fetch |
| Hound MCP tools not exercised live | `mcp_screenshot` (disabled, no proxy option), `cache_clear` and `version` (kept out of the allowlist; only the absence is asserted in tests) |

## 8a. Local PDF attachment (chat composer) and Hound recovery

Added after the first pass to close the remaining slices.

- **Sidecar `POST /v1/documents/extract`** (`apps/sidecar/src/documents/index.ts`).
  Takes only `{ path }`, requires an absolute `.pdf` path, resolves symlinks,
  refuses non-files, empty files, files over 25 MB, and any file inside
  OpenAgent's data root, the Hound home, or `~/.openagent`. Extraction runs in
  the managed Hound venv (`extract_pdf`, with `ocr_pdf` fallback for scanned
  documents) through `python -c`, with a minimal environment, no network, a 60 s
  timeout, cancellation, and an 8 MiB stdout cap. Returns at most 60 000
  characters with `truncated`/`totalCharacters` flags. Missing venv or missing
  `documents` profile returns `409 CAPABILITY_UNAVAILABLE` with the provision
  command. Local files still never pass through Hound's own file tools.
- **Desktop transport** `extract_document` + `validate_extracted_document`,
  `ChatActions::extract_document` seam (default unavailable for test doubles).
- **Composer UI**: paperclip button opens the platform path picker
  (`prompt_for_paths`, files only), a chip shows reading / ready (name, pages,
  OCR, truncation) / failed states with a remove button, and send is allowed
  with a document and an empty composer. The typed prompt stays in the
  transcript with an attachment chip; the model receives the prompt plus a
  `<document name="…" pages="…">` block. `ChatSession` keeps that block keyed
  by message so later turns still see the document without re-sending the file.
- **Bounded Hound recovery** (`platform/hound.rs`): a supervision loop probes
  the child every 10 s; if it exited or stopped accepting connections, Hound is
  restarted on the same loopback port (keeping the sidecar's MCP registration
  valid), log appended, with backoff 1 s / 2 s / 4 s and at most 3 restarts per
  5 minutes. `shutdown()` cancels supervision. Unit test covers the budget.

## 9. Not implemented in this pass (with reasons)

1. **`web_screenshot`** — disabled by the security blocker above.
3. **Neural reranking `intelligence` profile** — disabled (runtime model download
   outside managed provenance).
4. **XHR capture, selective `crawl_urls`, interactive browser `actions`** — not
   exposed (13.2.0-only or explicitly out of policy).
5. **Live desktop window / packaged verification.** Docker-backed checks are no
   longer blocked: Kiri runs the pinned Bifrost and Alpine images, so the Kiri
   sandbox suite (11/11), the live Bifrost acceptance workflow, and the ignored
   `gateway_container` lifecycle test all pass. The desktop was verified with
   headless GPUI Kit tests (including the settings page and the PDF attachment
   composer flow) and the Hound runtime was verified directly; the packaged
   application was not launched in this environment, so no new window
   screenshots were captured and packaged first-run provisioning was not
   re-exercised.
6. **Settings install control.** The Web & Research page reports real runtime
   status, profiles, capability availability, disabled capabilities, and a
   copyable provision command. Installing from inside the app is not wired: the
   provisioner needs `uv` and the lockfiles, neither of which ships in the
   packaged app yet.
7. **Cache controls.** Hound keeps its cache bounded (`cache_ttl: 300`, Hound's
   default size cap); no user-facing cache clear route was added because Hound's
   admin tools are MCP-only and stay out of the model-facing registry.

## 10. Files

Added:
- `apps/sidecar/src/documents/index.ts`
- `apps/sidecar/test/documents.test.ts`
- `apps/desktop/native/tests/chat_document.rs`
- `apps/sidecar/src/web/capabilities.ts`
- `apps/sidecar/src/web/hound/proxy-config.ts`
- `apps/sidecar/test/web-advanced.test.ts`
- `integrations/hound/requirements.documents.in`, `requirements.documents.lock.txt`
- `integrations/hound/requirements.browser.in`, `requirements.browser.lock.txt`
- `docs/web-intelligence/hound-capability-matrix.md`, `docs/web-intelligence/implementation-report.md`

Modified:
- `apps/desktop/native/src/features/chat/{chat_view,session,turn,actions}.rs`
- `apps/desktop/native/src/platform/{hound,host}.rs`
- `apps/sidecar/src/web/{contracts,schemas,validation,tools,index}.ts`
- `apps/sidecar/src/web/hound/{adapter,normalize,registration}.ts`
- `apps/sidecar/src/gateway/bifrost/mcp.ts`
- `apps/sidecar/src/server.ts`
- `apps/sidecar/test/{web-contracts,web-tools,web-hound,web-hound.live,web-agent}.test.ts`
- `scripts/provision-hound.ts`
- `apps/desktop/native/src/platform/hound.rs`
- `apps/desktop/native/src/contracts/mod.rs`, `src/transport/mod.rs`
- `apps/desktop/native/src/features/chat/{presentation,activity}.rs`
- `apps/desktop/native/src/features/workspace/mod.rs`
- `apps/desktop/native/tests/{a11y,ui}.rs`
- `integrations/hound/README.md`
- `docs/architecture/{ownership.json}`, `docs/frontend-architecture.md`, `docs/architecture-coverage.md`

Removed: none.
