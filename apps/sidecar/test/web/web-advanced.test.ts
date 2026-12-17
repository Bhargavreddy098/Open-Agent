import { describe, expect, test } from "bun:test"
import { mkdtempSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"
import {
  HOUND_PROXY_CONFIG_RELATIVE_PATH,
  WebCapabilityError,
  buildWebCapabilityStatus,
  createHoundBifrostProvider,
  resolveWebCapabilityEnablement,
  writeHoundProxyConfig,
  type WebExecutionContext,
} from "../../src/web/index.ts"

const BASE_URL = "http://127.0.0.1:18080"

interface RecordedRequest {
  readonly url: string
  readonly method: string
  readonly headers: Headers
  readonly bodyText: string
}

type FakeHandler = (request: RecordedRequest) => Response | Promise<Response>

const jsonResponse = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  })

const createFakeFetch = (
  handler: FakeHandler,
): { readonly fetchImpl: typeof globalThis.fetch; readonly requests: Array<RecordedRequest> } => {
  const requests: Array<RecordedRequest> = []
  const fetchImpl = (async (
    input: string | URL | Request,
    init?: RequestInit,
  ): Promise<Response> => {
    const request = input instanceof Request ? input : new Request(String(input), init)
    const bodyText = request.body === null ? "" : await request.clone().text()
    requests.push({
      url: request.url,
      method: request.method,
      headers: request.headers,
      bodyText,
    })
    return handler(requests[requests.length - 1] as RecordedRequest)
  }) as typeof globalThis.fetch
  return { fetchImpl, requests }
}

const makeContext = (callId: string): WebExecutionContext => ({
  callId,
  signal: new AbortController().signal,
})

const toolResultResponse = (toolCallId: string, payload: unknown): Response =>
  jsonResponse({
    role: "tool",
    tool_call_id: toolCallId,
    content: JSON.stringify(payload),
  })

const parseArguments = (
  bodyText: string,
): { readonly id: string; readonly name: string; readonly arguments: Record<string, unknown> } => {
  const envelope = JSON.parse(bodyText) as {
    id: string
    function: { name: string; arguments: string }
  }
  return {
    id: envelope.id,
    name: envelope.function.name,
    arguments: JSON.parse(envelope.function.arguments) as Record<string, unknown>,
  }
}

const makeProvider = (
  handler: FakeHandler,
  overrides: Partial<Parameters<typeof createHoundBifrostProvider>[0]> = {},
) => {
  const fake = createFakeFetch(handler)
  const management = new BifrostManagementClient({
    baseURL: BASE_URL,
    username: "admin",
    password: Secret.make("admin-password"),
    fetchImpl: fake.fetchImpl,
  })
  const provider = createHoundBifrostProvider({
    management,
    virtualKey: Secret.make("sk-bf-web-tools"),
    searchToolName: "hound-mcp_smart_search",
    fetchToolName: "hound-mcp_smart_fetch",
    crawlToolName: "hound-mcp_smart_crawl",
    egressProxyUrl: "http://openagent:secret@127.0.0.1:53535",
    ...overrides,
  })
  return { provider, requests: fake.requests }
}

const fetchPayload = (overrides: Record<string, unknown> = {}): Record<string, unknown> => ({
  status: 200,
  content: ["# Title\n\nBody text."],
  url: "https://example.com/report.pdf",
  error: "",
  content_ok: true,
  fetcher_used: "http",
  extracted_type: "markdown",
  total_extracted_chars: 20,
  is_truncated: false,
  metadata: {
    title: "Report",
    author: "Ada Lovelace",
    published_time: "2026-01-02",
    description: "Quarterly report",
  },
  quality_score: 0.93,
  page_type: "pdf",
  source_type: "official-docs",
  is_official: true,
  is_stale: false,
  table_of_contents: [{ level: 1, title: "Summary", page: 1, end_page: 2 }],
  links: { citations: [{ url: "https://example.com/source", text: "Source" }], primary_source: "https://example.com/source" },
  ...overrides,
})

describe("Hound search extensions", () => {
  test("maps exclusion, location, and surfaces verified metadata", async () => {
    const { provider, requests } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(parsed.id, {
        results: [
          {
            title: "Rust Reference",
            url: "https://doc.rust-lang.org/reference/",
            snippet: "The Rust reference.",
            source: "brave,yandex",
            source_type: "docs",
            relevance_score: 0.91,
            fetch_relevance: "high",
            engines_consensus: "2 of 4",
          },
        ],
        engines_used: ["brave", "yandex"],
        engine_blocked: [],
        rerank_mode: "consensus",
        related_queries: ["rust borrow checker", "rust lifetimes", "rust traits", "rust macros", "rust unsafe", "rust editions"],
        error: "",
      })
    })

    const response = await provider.search(
      {
        query: "rust reference",
        limit: 3,
        page: 0,
        location: "Berlin, DE",
        excludeSites: ["pinterest.com"],
        site: "doc.rust-lang.org",
        freshness: "month",
        language: "en",
        region: "de",
      },
      makeContext("call_search_ext"),
    )

    expect(parseArguments(requests[0]?.bodyText ?? "{}").arguments).toEqual({
      query: "rust reference",
      options: {
        max_results: 12,
        cache_ttl: 300,
        page: 0,
        language: "en",
        region: "de",
        location: "Berlin, DE",
        site: "doc.rust-lang.org",
        exclude_sites: ["pinterest.com"],
        freshness: "month",
      },
    })
    expect(response).toEqual({
      query: "rust reference",
      partial: false,
      results: [
        {
          title: "Rust Reference",
          url: "https://doc.rust-lang.org/reference/",
          snippet: "The Rust reference.",
          domain: "doc.rust-lang.org",
          source: "brave,yandex",
          sourceType: "docs",
          consensus: "2 of 4",
          relevance: 0.91,
          fetchHint: "high",
        },
      ],
      relatedQueries: [
        "rust borrow checker",
        "rust lifetimes",
        "rust traits",
        "rust macros",
        "rust unsafe",
      ],
      ranking: "consensus",
    })
  })
})

describe("Hound fetch extensions", () => {
  test("browser rendering is opt-in, proxied, and uncached", async () => {
    const { provider, requests } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(
        parsed.id,
        fetchPayload({ url: "https://example.com/app", extracted_type: "text", metadata: {}, table_of_contents: [] }),
      )
    })
    const response = await provider.fetch(
      { url: "https://example.com/app", maxCharacters: 5000, render: "browser", format: "text" },
      makeContext("call_render_1"),
    )
    expect(parseArguments(requests[0]?.bodyText ?? "{}").arguments).toEqual({
      url: "https://example.com/app",
      extraction_type: "text",
      max_content_chars: 5000,
      timeout: 40_000,
      force_fetcher: "stealthy",
      cache_ttl: 0,
      options: {
        proxy: "http://openagent:secret@127.0.0.1:53535",
        respect_robots: false,
        main_content_only: true,
        use_trafilatura: true,
        include_media: false,
        include_links: false,
      },
    })
    expect(response).toMatchObject({ url: "https://example.com/app", contentFormat: "text" })
  })

  test("focus, selector, offset, pdf pages, and links map to smart_fetch arguments", async () => {
    const { provider, requests } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(
        parsed.id,
        fetchPayload({
          extracted_type: "article",
          total_extracted_chars: 90,
          is_truncated: true,
          next_offset: 40,
          cached: false,
        }),
      )
    })
    const response = await provider.fetch(
      {
        url: "https://example.com/report.pdf",
        maxCharacters: 40,
        format: "article",
        cssSelector: "article > p",
        focus: "quarterly revenue",
        offset: 12,
        includeLinks: true,
        pdfPages: "1-3",
      },
      makeContext("call_fetch_ext"),
    )

    expect(parseArguments(requests[0]?.bodyText ?? "{}").arguments).toEqual({
      url: "https://example.com/report.pdf",
      extraction_type: "article",
      max_content_chars: 40,
      timeout: 25_000,
      force_fetcher: "http",
      cache_ttl: 300,
      offset: 12,
      css_selector: "article > p",
      focus: "quarterly revenue",
      pages: "1-3",
      options: {
        proxy: "http://openagent:secret@127.0.0.1:53535",
        respect_robots: false,
        main_content_only: true,
        use_trafilatura: true,
        include_media: false,
        include_links: true,
      },
    })
    expect(response).toMatchObject({
      url: "https://example.com/report.pdf",
      title: "Report",
      contentFormat: "article",
      truncated: true,
      nextOffset: 40,
      pageType: "pdf",
      sourceType: "official-docs",
      official: true,
      qualityScore: 0.93,
      metadata: {
        publishedAt: "2026-01-02",
        author: "Ada Lovelace",
        description: "Quarterly report",
      },
      tableOfContents: [{ level: 1, title: "Summary", page: 1, endPage: 2 }],
      links: [{ url: "https://example.com/source", text: "Source" }],
      primarySource: "https://example.com/source",
    })
  })

  test("bulk fetch reports per-URL results and failures", async () => {
    const { provider, requests } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(parsed.id, {
        total: 2,
        successful: 1,
        results: [
          fetchPayload({ url: "https://example.com/a", metadata: { title: "A" }, table_of_contents: [] }),
          fetchPayload({
            url: "https://example.com/b",
            status: 0,
            content_ok: false,
            error: "error sending request for url: proxy CONNECT failed: HTTP/1.1 403 Forbidden",
          }),
        ],
      })
    })
    const response = await provider.fetch(
      { urls: ["https://example.com/a", "https://example.com/b"], maxCharacters: 2000 },
      makeContext("call_bulk_1"),
    )
    expect(parseArguments(requests[0]?.bodyText ?? "{}").arguments).toMatchObject({
      urls: ["https://example.com/a", "https://example.com/b"],
      force_fetcher: "http",
    })
    expect(response).toMatchObject({
      total: 2,
      successful: 1,
      failures: [
        { url: "https://example.com/b", error: "The URL is not allowed by the web security policy." },
      ],
    })
    if (!("results" in response)) throw new Error("expected bulk response")
    expect(response.results).toHaveLength(1)
    expect(response.results[0]?.title).toBe("A")
  })

  test("missing PDF support maps to a capability error, not a generic failure", async () => {
    const { provider } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(
        parsed.id,
        fetchPayload({
          status: 200,
          content_ok: false,
          content: [],
          error: "PDF extraction requires pdfplumber. Run: pip install hound-mcp[all]",
        }),
      )
    })
    await expect(
      provider.fetch(
        { url: "https://example.com/report.pdf", maxCharacters: 2000 },
        makeContext("call_pdf_missing"),
      ),
    ).rejects.toMatchObject({ code: "capability_unavailable" })
  })
})

describe("Hound crawl", () => {
  const crawlPayload = (overrides: Record<string, unknown> = {}): Record<string, unknown> => ({
    start_url: "https://docs.example.com/",
    pages: [
      {
        url: "https://docs.example.com/docs/intro",
        depth: 0,
        status: 200,
        content_ok: true,
        title: "Intro",
        page_type: "article",
        content: ["# Intro\n\nWelcome."],
        content_chars: 20,
        is_truncated: false,
        next_offset: 0,
        lastmod: "",
        error: "",
      },
      {
        url: "https://docs.example.com/docs/auth",
        depth: 1,
        status: 403,
        content_ok: false,
        title: "",
        page_type: "js_shell",
        content: [],
        content_chars: 0,
        is_truncated: false,
        next_offset: 0,
        lastmod: "",
        error: "blocked_by_server",
      },
    ],
    pages_crawled: 2,
    pages_discovered: 9,
    discover_only: false,
    truncated_by_budget: true,
    truncated_by_max_pages: false,
    truncated_by_time: false,
    sitemap_used: true,
    sitemaps: ["https://docs.example.com/sitemap.xml"],
    duration_ms: 1200,
    error: "",
    ...overrides,
  })

  test("sends conservative bounded smart_crawl options and normalizes pages", async () => {
    const { provider, requests } = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(parsed.id, crawlPayload())
    })
    const response = await provider.crawl(
      {
        url: "https://docs.example.com/",
        focus: "authentication",
        maxPages: 4,
        maxDepth: 2,
        pathInclude: ["/docs"],
        pathExclude: ["/docs/legacy"],
        sitemap: "auto",
        maxTotalCharacters: 12_000,
      },
      makeContext("call_crawl_1"),
    )
    expect(parseArguments(requests[0]?.bodyText ?? "{}")).toEqual({
      id: "call_crawl_1",
      name: "hound-mcp_smart_crawl",
      arguments: {
        url: "https://docs.example.com/",
        discover_only: false,
        focus: "authentication",
        options: {
          max_pages: 4,
          max_depth: 2,
          max_content_chars_per: 6000,
          max_total_chars: 12_000,
          concurrency: 2,
          cache_ttl: 300,
          respect_robots: false,
          force_fetcher: "http",
          timeout: 15_000,
          deadline_ms: 45_000,
          sitemap: "auto",
          path_include: ["/docs"],
          path_exclude: ["/docs/legacy"],
        },
      },
    })
    expect(response).toEqual({
      startUrl: "https://docs.example.com/",
      pages: [
        {
          url: "https://docs.example.com/docs/intro",
          depth: 0,
          status: 200,
          contentOk: true,
          title: "Intro",
          pageType: "article",
          content: "# Intro\n\nWelcome.",
          truncated: false,
          contentCharacters: 20,
        },
        {
          url: "https://docs.example.com/docs/auth",
          depth: 1,
          status: 403,
          contentOk: false,
          pageType: "js_shell",
          content: "",
          truncated: false,
          contentCharacters: 0,
          error: "blocked_by_server",
        },
      ],
      pagesCrawled: 2,
      pagesDiscovered: 9,
      discoverOnly: false,
      sitemapUsed: true,
      truncated: { byBudget: true, byMaxPages: false, byTime: false },
    })
  })

  test("forwards discovery-only mode and maps crawl-level blocks", async () => {
    const discovered = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(parsed.id, crawlPayload({ discover_only: true }))
    })
    const discovery = await discovered.provider.crawl(
      { url: "https://docs.example.com/", maxPages: 5, maxDepth: 1, maxTotalCharacters: 20_000, discoverOnly: true },
      makeContext("call_crawl_map"),
    )
    expect(parseArguments(discovered.requests[0]?.bodyText ?? "{}").arguments).toMatchObject({
      discover_only: true,
      options: { sitemap: false },
    })
    expect(discovery.discoverOnly).toBe(true)

    const blocked = makeProvider((request) => {
      const parsed = parseArguments(request.bodyText)
      return toolResultResponse(
        parsed.id,
        crawlPayload({ pages: [], error: "URL is not allowed: internal/private address" }),
      )
    })
    const error = await blocked.provider
      .crawl(
        { url: "https://docs.example.com/", maxPages: 5, maxDepth: 1, maxTotalCharacters: 20_000 },
        makeContext("call_crawl_blocked"),
      )
      .then(
        () => null,
        (caught: unknown) => caught,
      )
    expect(error).toBeInstanceOf(WebCapabilityError)
    expect((error as WebCapabilityError).code).toBe("blocked")
  })

  test("crawl is unavailable when no crawl tool was granted", async () => {
    const fake = createFakeFetch(() => {
      throw new Error("should not call the gateway")
    })
    const provider = createHoundBifrostProvider({
      management: new BifrostManagementClient({
        baseURL: BASE_URL,
        username: "admin",
        password: Secret.make("admin-password"),
        fetchImpl: fake.fetchImpl,
      }),
      virtualKey: Secret.make("sk-bf-web-tools"),
      searchToolName: "hound-mcp_smart_search",
      fetchToolName: "hound-mcp_smart_fetch",
      egressProxyUrl: "http://openagent:secret@127.0.0.1:53535",
    })
    await expect(
      provider.crawl(
        { url: "https://docs.example.com/", maxPages: 5, maxDepth: 1, maxTotalCharacters: 20_000 },
        makeContext("call_crawl_off"),
      ),
    ).rejects.toMatchObject({ code: "capability_unavailable" })
  })
})

describe("Hound egress proxy configuration", () => {
  test("writes the guarded loopback proxy into the isolated runtime home", async () => {
    const home = mkdtempSync(join(tmpdir(), "openagent-hound-proxy-"))
    try {
      const written = await writeHoundProxyConfig({
        houndHome: home,
        egressProxyUrl: "http://openagent:secret@127.0.0.1:53535/",
      })
      expect(written).toBe(join(home, HOUND_PROXY_CONFIG_RELATIVE_PATH))
      expect(JSON.parse(readFileSync(written, "utf8"))).toEqual({
        proxies: ["http://openagent:secret@127.0.0.1:53535"],
      })
    } finally {
      rmSync(home, { recursive: true, force: true })
    }
  })

  test("rejects a proxy URL outside the loopback guard", async () => {
    const home = mkdtempSync(join(tmpdir(), "openagent-hound-proxy-bad-"))
    try {
      await expect(
        writeHoundProxyConfig({ houndHome: home, egressProxyUrl: "https://remote.example:8080" }),
      ).rejects.toThrow("loopback guard")
      await expect(
        writeHoundProxyConfig({ houndHome: home, egressProxyUrl: "not a url" }),
      ).rejects.toThrow("valid URL")
      await expect(writeHoundProxyConfig({ houndHome: " ", egressProxyUrl: "http://127.0.0.1:1" })).rejects.toThrow(
        "Hound home is required",
      )
    } finally {
      rmSync(home, { recursive: true, force: true })
    }
  })
})

describe("Web capability status route", () => {
  test("reports profiles, enablement, and disabled capabilities without the bearer token leaking", async () => {
    const { createSidecarApp } = await import("../../src/server.ts")
    const status = buildWebCapabilityStatus({
      configured: true,
      profiles: ["core", "documents"],
      enablement: resolveWebCapabilityEnablement({
        providerConfigured: true,
        egressGuardConfigured: true,
        profiles: ["core", "documents"],
      }),
    })
    const app = createSidecarApp({ token: "test-token", webCapabilities: status })
    const unauthorized = await app(
      new Request("http://127.0.0.1:12345/v1/web/capabilities"),
    )
    expect(unauthorized.status).toBe(401)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/web/capabilities", {
        headers: { authorization: "Bearer test-token" },
      }),
    )
    expect(response.status).toBe(200)
    const body = (await response.json()) as Record<string, unknown>
    expect(body).toMatchObject({
      provider: "hound",
      engineVersion: "12.4.1",
      configured: true,
      profiles: ["core", "documents"],
      capabilities: {
        webSearch: true,
        webFetch: true,
        webCrawl: true,
        browserRendering: false,
        screenshot: false,
        pdfExtraction: true,
        ocr: true,
        neuralRanking: false,
      },
    })
    expect(body.disabled).toEqual([])
  })
})
