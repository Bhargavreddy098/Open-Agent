import { describe, expect, test } from "bun:test"
import {
  WEB_DISABLED_CAPABILITIES,
  WEB_FRESHNESS_VALUES,
  WEB_LIMITS,
  WEB_SECURITY_POLICY,
  WEB_TOOL_NAMES,
  resolveWebCapabilityEnablement,
  truncateText,
} from "../../src/web/contracts.ts"
import {
  webCrawlInputSchema,
  webFetchInputSchema,
  webSearchInputSchema,
} from "../../src/web/schemas.ts"
import {
  parseWebCrawlInput,
  parseWebFetchInput,
  parseWebSearchInput,
} from "../../src/web/validation.ts"
import { resolveHoundProfiles } from "../../src/web/capabilities.ts"

describe("web capability contracts", () => {
  test("exposes search, fetch, and crawl aliases with an explicit security policy", () => {
    expect(WEB_TOOL_NAMES).toEqual({
      webSearch: "web_search",
      webFetch: "web_fetch",
      webCrawl: "web_crawl",
    })
    expect(WEB_DISABLED_CAPABILITIES).toEqual([])
    expect(WEB_SECURITY_POLICY).toEqual({
      webFetchRequiresEgressGuard: true,
      proxyOverridesAllowed: false,
      resultExtractionEnabled: false,
      browserNavigationRequiresEgressGuard: true,
      screenshotRequiresEgressGuard: true,
      pdfPasswordSupported: false,
      localFileAccessThroughProvider: false,
    })
  })

  test("web fetch and crawl require both a provider and the egress guard", () => {
    const none = resolveWebCapabilityEnablement({
      providerConfigured: false,
      egressGuardConfigured: false,
    })
    expect(none).toEqual({
      webSearch: false,
      webFetch: false,
      webCrawl: false,
      browserRendering: false,
      screenshot: false,
      pdfExtraction: false,
      ocr: false,
      neuralRanking: false,
    })
    const unguarded = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: false,
    })
    expect(unguarded.webSearch).toBe(true)
    expect(unguarded.webFetch).toBe(false)
    expect(unguarded.webCrawl).toBe(false)
    expect(unguarded.browserRendering).toBe(false)
    expect(unguarded.pdfExtraction).toBe(false)

    const coreOnly = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: true,
      profiles: ["core"],
    })
    expect(coreOnly).toEqual({
      webSearch: true,
      webFetch: true,
      webCrawl: true,
      browserRendering: false,
      screenshot: false,
      pdfExtraction: false,
      ocr: false,
      neuralRanking: false,
    })

    const full = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: true,
      profiles: ["core", "browser", "documents", "intelligence"],
    })
    expect(full).toEqual({
      webSearch: true,
      webFetch: true,
      webCrawl: true,
      browserRendering: true,
      screenshot: false,
      pdfExtraction: true,
      ocr: true,
      neuralRanking: true,
    })

    // Screenshot only turns on when the provisioned Hound runtime carries the
    // proxy patch for its auto stealthy session.
    const patched = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: true,
      profiles: ["core", "browser"],
      screenshotPatchApplied: true,
    })
    expect(patched.screenshot).toBe(true)
    const unpatched = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: true,
      profiles: ["core", "browser"],
      screenshotPatchApplied: false,
    })
    expect(unpatched.screenshot).toBe(false)
  })

  test("host-reported profiles default to core and ignore unknown values", () => {
    expect(resolveHoundProfiles({})).toEqual(["core"])
    expect(resolveHoundProfiles({ OPENAGENT_HOUND_PROFILES: " " })).toEqual(["core"])
    expect(resolveHoundProfiles({ OPENAGENT_HOUND_PROFILES: "documents,bogus" })).toEqual([
      "core",
      "documents",
    ])
    expect(
      resolveHoundProfiles({ OPENAGENT_HOUND_PROFILES: "core,browser,browser" }),
    ).toEqual(["core", "browser"])
  })

  test("schemas match validation bounds and keep additional properties closed", () => {
    expect(webSearchInputSchema.additionalProperties).toBe(false)
    expect(webSearchInputSchema.required).toEqual(["query"])
    expect(webSearchInputSchema.properties.query.maxLength).toBe(WEB_LIMITS.queryMaxLength)
    expect(webSearchInputSchema.properties.limit.maximum).toBe(WEB_LIMITS.searchResultsMax)
    expect(webSearchInputSchema.properties.excludeSites.anyOf[0]?.maxItems).toBe(
      WEB_LIMITS.excludeSitesMax,
    )
    expect(webFetchInputSchema.additionalProperties).toBe(false)
    expect(webFetchInputSchema.properties.url.pattern).toBe("^https://")
    expect(webFetchInputSchema.properties.urls.maxItems).toBe(WEB_LIMITS.bulkUrlsMax)
    expect(webFetchInputSchema.properties.maxCharacters.minimum).toBe(
      WEB_LIMITS.fetchCharactersMin,
    )
    expect(webFetchInputSchema.properties.maxCharacters.maximum).toBe(
      WEB_LIMITS.fetchCharactersMax,
    )
    expect(webCrawlInputSchema.additionalProperties).toBe(false)
    expect(webCrawlInputSchema.required).toEqual(["url"])
    expect(webCrawlInputSchema.properties.maxPages.maximum).toBe(WEB_LIMITS.crawlPagesMax)
    expect(webCrawlInputSchema.properties.maxDepth.maximum).toBe(WEB_LIMITS.crawlDepthMax)
    expect(WEB_FRESHNESS_VALUES).toEqual(["day", "week", "month", "year"])
  })
})

describe("web search input validation", () => {
  test("applies defaults and trims query", () => {
    expect(parseWebSearchInput({ query: "  golang docs  " })).toEqual({
      ok: true,
      value: { query: "golang docs", limit: 5, page: 0 },
    })
  })

  test("accepts bounded hints, exclusion list, and freshness", () => {
    expect(
      parseWebSearchInput({
        query: "rust",
        limit: 10,
        page: 4,
        language: "en-US",
        region: "us",
        location: "London, UK",
        site: "doc.rust-lang.org",
        excludeSites: ["pinterest.com", "pinterest.com", "quora.com"],
        freshness: "month",
      }),
    ).toEqual({
      ok: true,
      value: {
        query: "rust",
        limit: 10,
        page: 4,
        language: "en-US",
        region: "us",
        location: "London, UK",
        site: "doc.rust-lang.org",
        excludeSites: ["pinterest.com", "quora.com"],
        freshness: "month",
      },
    })
  })

  test("rejects empty, oversized, unknown, and malformed fields", () => {
    expect(parseWebSearchInput({ query: "   " }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x".repeat(WEB_LIMITS.queryMaxLength + 1) }).ok).toBe(
      false,
    )
    expect(parseWebSearchInput({ query: "x", limit: 0 }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", limit: 11 }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", limit: 2.5 }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", page: -1 }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", page: 11 }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", language: "en_US" }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", region: "usa" }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", site: "-bad.example" }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", excludeSites: ["http://a.com"] }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", excludeSites: [] }).ok).toBe(false)
    expect(
      parseWebSearchInput({ query: "x", excludeSites: ["a.com", "b.com", "c.com", "d.com", "e.com", "f.com"] }).ok,
    ).toBe(false)
    expect(parseWebSearchInput({ query: "x", location: "a$b" }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", freshness: "hour" }).ok).toBe(false)
    expect(parseWebSearchInput({ query: "x", apiKey: "secret" }).ok).toBe(false)
    expect(parseWebSearchInput(null).ok).toBe(false)
  })
})

describe("web fetch input validation", () => {
  test("accepts public https urls and applies default bounds", () => {
    expect(parseWebFetchInput({ url: "https://example.com/article" })).toEqual({
      ok: true,
      value: {
        url: "https://example.com/article",
        maxCharacters: WEB_LIMITS.fetchCharactersDefault,
      },
    })
  })

  test("accepts explicit reply controls within bounds", () => {
    expect(
      parseWebFetchInput({
        url: "https://example.com/report.pdf",
        maxCharacters: 1234,
        format: "text",
        cssSelector: "article > p",
        focus: "quarterly revenue",
        offset: 2000,
        render: "browser",
        includeLinks: true,
        pdfPages: "1-3,9",
      }),
    ).toEqual({
      ok: true,
      value: {
        url: "https://example.com/report.pdf",
        maxCharacters: 1234,
        format: "text",
        cssSelector: "article > p",
        focus: "quarterly revenue",
        offset: 2000,
        render: "browser",
        includeLinks: true,
        pdfPages: "1-3,9",
      },
    })
  })

  test("accepts bounded bulk urls and rejects controls that only apply to one page", () => {
    expect(
      parseWebFetchInput({
        urls: ["https://example.com/a", "https://example.com/a", "https://example.com/b"],
        format: "markdown",
      }),
    ).toEqual({
      ok: true,
      value: {
        urls: ["https://example.com/a", "https://example.com/b"],
        format: "markdown",
        maxCharacters: WEB_LIMITS.fetchCharactersDefault,
      },
    })
    expect(parseWebFetchInput({ urls: [] }).ok).toBe(false)
    expect(
      parseWebFetchInput({
        urls: ["https://a.example/", "https://b.example/", "https://c.example/", "https://d.example/", "https://e.example/"],
      }).ok,
    ).toBe(false)
    expect(
      parseWebFetchInput({ urls: ["https://example.com/"], option: { source: "web" } }).ok,
    ).toBe(false)
    expect(
      parseWebFetchInput({ urls: ["https://example.com/"], focus: "revenue" }).ok,
    ).toBe(false)
    expect(
      parseWebFetchInput({ url: "https://example.com/", urls: ["https://example.com/"] }).ok,
    ).toBe(false)
  })

  test("rejects non-https schemes, credentials, whitespace, and invalid bounds", () => {
    expect(parseWebFetchInput({ url: "http://example.com/" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "file:///etc/passwd" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "javascript:alert(1)" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://user:pass@example.com/" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/ path" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "not a url" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", maxCharacters: 499 }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", maxCharacters: 50_001 }).ok).toBe(
      false,
    )
    expect(parseWebFetchInput({ url: "https://example.com/", proxy: "http://127.0.0.1" }).ok).toBe(
      false,
    )
    expect(parseWebFetchInput({ url: `https://example.com/${"a".repeat(2048)}` }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", format: "html" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", render: "stealthy" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", offset: -1 }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", pdfPages: "all" }).ok).toBe(false)
    expect(parseWebFetchInput({ url: "https://example.com/", pdfPassword: "x" }).ok).toBe(false)
    expect(
      parseWebFetchInput({ url: "https://example.com/", cssSelector: "div); evil(" }).ok,
    ).toBe(false)
  })
})

describe("web crawl input validation", () => {
  test("applies conservative defaults", () => {
    expect(parseWebCrawlInput({ url: "https://docs.example.com/" })).toEqual({
      ok: true,
      value: {
        url: "https://docs.example.com/",
        maxPages: 5,
        maxDepth: 1,
        maxTotalCharacters: WEB_LIMITS.crawlTotalCharactersDefault,
      },
    })
  })

  test("accepts bounded crawl controls", () => {
    expect(
      parseWebCrawlInput({
        url: "https://docs.example.com/",
        focus: "authentication",
        maxPages: 10,
        maxDepth: 2,
        pathInclude: ["/docs", "/api"],
        pathExclude: ["/docs/legacy"],
        discoverOnly: true,
        sitemap: "auto",
        maxTotalCharacters: 4000,
      }),
    ).toEqual({
      ok: true,
      value: {
        url: "https://docs.example.com/",
        focus: "authentication",
        maxPages: 10,
        maxDepth: 2,
        pathInclude: ["/docs", "/api"],
        pathExclude: ["/docs/legacy"],
        discoverOnly: true,
        sitemap: "auto",
        maxTotalCharacters: 4000,
      },
    })
  })

  test("rejects unbounded or unsafe crawl input", () => {
    expect(parseWebCrawlInput({ url: "http://docs.example.com/" }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", maxPages: 11 }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", maxPages: 0 }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", maxDepth: 3 }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", sitemap: true }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", maxTotalCharacters: 61_000 }).ok).toBe(
      false,
    )
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", pathInclude: ["docs"] }).ok).toBe(
      false,
    )
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", actions: [] }).ok).toBe(false)
    expect(parseWebCrawlInput({ url: "https://docs.example.com/", password: "x" }).ok).toBe(false)
  })
})

describe("text truncation", () => {
  test("counts unicode code points and reports truncation", () => {
    expect(truncateText("😀😀😀", 2)).toEqual({
      text: "😀😀",
      truncated: true,
      totalCharacters: 3,
    })
    expect(truncateText("short", 5)).toEqual({
      text: "short",
      truncated: false,
      totalCharacters: 5,
    })
  })
})
