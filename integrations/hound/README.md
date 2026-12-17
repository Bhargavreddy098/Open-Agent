# Hound MCP Runtime

OpenAgent provisions Hound as its local, keyless web research provider.
The desktop host launches Hound as a child process on `127.0.0.1` and registers
it with the existing Bifrost gateway as an HTTP MCP client. Only these three MCP
tools are allowlisted and exposed to agents:

- `mcp_smart_search` -> OpenAgent tool alias `web_search`
- `mcp_smart_fetch` -> OpenAgent tool alias `web_fetch` (page reading, PDFs, opt-in browser rendering, bulk fetch)
- `mcp_smart_crawl` -> OpenAgent tool alias `web_crawl`

`mcp_screenshot`, `cache_clear`, and `version` stay hidden behind both the Bifrost
client allowlist and the MCP virtual key grant. `mcp_screenshot` is additionally
blocked by policy: its browser session cannot carry OpenAgent's egress proxy.
The full audit lives in `docs/web-intelligence/hound-capability-matrix.md`.

## Pin and provenance

- Package: `hound-mcp==12.4.1` (PyPI)
- Wheel SHA-256: `d3991ef05187671183aed1e8c5092a92258c42d0616b19d6652752b78f062f36`
- Source: <https://github.com/dondai1234/master-fetch> tag `v12.4.1`
  (commit `1dab81b7fc03721688cfb7775fc1222c7f9805ba`)
- Compatibility pin: `mcp==1.30.0` (`mcp>=2` crashes Hound 12.4.1 at startup
  because its server code targets the MCP v1 SDK API).
- All transitive packages are pinned with hashes in
  `requirements.lock.txt` (generated with `uv pip compile --generate-hashes` and
  installed with `pip --require-hashes --no-deps`).

Hound's wheel includes self-update / self-repair helpers. OpenAgent never
invokes `hound -u`, `--reinstall`, or `--doctor`; the host launches the verified
venv Python with `-m master_fetch --http --host 127.0.0.1 --port <ephemeral>`,
which bypasses the self-repair CLI wrapper and avoids runtime package installs.

## Provisioning

```bash
bun run provision:hound                       # core only (default)
bun run provision:hound -- --profile documents   # PDF text, tables, ToC, OCR
bun run provision:hound -- --profile browser     # JS rendering + managed Chromium
```

Profiles are additive and idempotent: running the command again with an extra
profile installs only what is missing and updates the manifest. `--force`
rebuilds the whole home from scratch.

| Profile | Adds | Lockfile |
|---|---|---|
| `core` | Hound, search, HTTP fetch/extraction, crawl, cache | `requirements.lock.txt` |
| `documents` | `pdfplumber`, `pypdfium2`, `rapidocr`, `onnxruntime` and their deps | `requirements.documents.lock.txt` |
| `browser` | `patchright`, `playwright`, `browserforge` plus managed Chromium in `runtime-home/AppData/Local/ms-playwright` | `requirements.browser.lock.txt` |

Profile lockfiles are compiled with `uv pip compile --universal --generate-hashes
--python-version 3.11 -c requirements.lock.txt <profile>.in`, so shared packages
keep the exact base pins and every artifact is hash-verified at install time.
The `intelligence` profile is not offered: Hound's neural reranker downloads an
80 MB ONNX model from HuggingFace on first use instead of installing it during
provisioning. Search falls back to cross-engine consensus ranking without it.

The core script:

1. Resolves a Python >= 3.11 executable from trusted local paths (or
   `OPENAGENT_HOUND_PYTHON` / `--python <absolute path>`). It never uses `PATH`.
2. Creates an isolated venv at
   `%USERPROFILE%\.openagent\desktop\tools\hound\12.4.1\venv` (or
   `$OPENAGENT_HOUND_HOME/venv`, or under `$OPENAGENT_DATA_DIR`).
3. Installs the hash-locked requirements and verifies `hound-mcp==12.4.1` and
   `mcp==1.30.0`.
4. Writes `manifest.json` beside the venv with the pinned version, hashes,
   commit, Python version, installed `profiles`, and relative executable paths.

The command is idempotent: a matching manifest skips the install. Use
`--force` to rebuild a mismatched or partial directory.

The runtime never installs packages, runs `pip`, or searches `PATH`.

## Runtime integration

- Host launch arguments: `--http --host 127.0.0.1 --port <ephemeral loopback>`.
- The sidecar receives `OPENAGENT_HOUND_HOME` and `OPENAGENT_HOUND_PROFILES`
  (from the manifest) so it can detect installed profiles and expose
  `GET /v1/web/capabilities`.
- The host clears the inherited environment and passes only system variables,
  a minimal `PATH` pointing at the venv, isolated `HOME`/`USERPROFILE`/`TEMP`,
  and Python deterministic flags. Gateway credentials, sidecar tokens, API
  keys, and other application secrets are not passed to Hound.
- Hound is registered in Bifrost through `POST /api/mcp/client` with
  `tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl"]` and an HTTP
  connection to `http://host.docker.internal:<port>/mcp` (the gateway container
  reaches the host loopback listener) or `http://127.0.0.1:<port>/mcp` for a
  host gateway.
- Tool execution uses explicit Bifrost `POST /v1/mcp/tool/execute` calls with
  `x-bf-vk` set to a dedicated MCP-only virtual key. The key has
  `allow_all_providers: false`, empty `provider_configs`, and one `mcp_configs`
  grant for `hound` with only the three allowed tools. Automatic MCP tool
  injection remains disabled in Bifrost.
- `web_fetch` uses Hound's HTTP fetcher (`force_fetcher: "http"`) by default and
  passes OpenAgent's egress-guard proxy in `options.proxy`. `render="browser"`
  pins `force_fetcher: "stealthy"` with the same `options.proxy`; Hound then
  starts a one-off browser whose context carries the proxy, so navigation and
  subresources are CONNECT-validated by the guard. Hound's `respect_robots`
  option is kept `false` because Hound's robots.txt fetch bypasses the
  configured proxy; keeping it off ensures every outbound request goes through
  the egress guard.
- `web_crawl` is pinned to `force_fetcher: "http"` with conservative caps
  (max 10 pages, depth 2, 6 000 chars/page, total budget 2 000–60 000 chars,
  45 s deadline, concurrency 2, one crawl at a time). Crawl and sitemap requests
  reach the guard because the sidecar writes the guard URL into
  `runtime-home/.hound/search_proxies.json` before the web tools are exposed.
- Encrypted PDFs, interactive browser actions (`actions`), local files, and
  screenshots are not exposed. Screenshot capture stays disabled with its reason
  reported by `/v1/web/capabilities`.
- Hound receives the egress proxy URL including its loopback proxy credential
  because the proxy requires it. It does not receive Bifrost management
  credentials, the sidecar token, provider keys, or the vault token.

## Metrics baseline

Measured on the provisioning host (Windows, Python 3.14.11):

| Installed set | Size |
|---|---|
| `core` venv | 124 MiB |
| `core` + `documents` (venv) | 422 MiB |
| `core` + `documents` + `browser` (venv 673 MiB + managed Chromium 719 MiB) | 1 366 MiB |

Runtime smoke through the real egress guard (2026-12-17, same host):

| Operation | Result | Latency |
|---|---|---|
| HTTP fetch (`https://example.com/`) | 200, `content_ok` | 0.41 s |
| PDF fetch (`orimi.com/pdf-test.pdf`, documents profile) | 200, `page_type=pdf`, `quality_score=1.0`, Markdown with metadata header | 2.74 s (cold, includes imports) |
| Browser render (`force_fetcher=stealthy` via proxy) | 200, `fetcher_used=stealthy`, `content_ok` | included in the crawl smoke run |
| Crawl (`https://example.com/`, depth 0) | 1 page, `content_ok` | — |
| Blocked destination (`https://localtest.me/`) | proxy CONNECT 403, 11 blocked connections recorded | — |

Provisioning is a one-time developer/install step; it is not part of app
startup. Installed-but-inactive browser and OCR dependencies consume disk only;
no Chromium or OCR worker runs until a request needs it.
