import { describe, expect, test } from "bun:test"
import {
  WEB_TOOL_NAMES,
  WebCapabilityError,
  createWebTools,
  resolveWebCapabilityEnablement,
  type WebExecutionContext,
  type WebFetchResponse,
  type WebSearchResponse,
} from "../../src/web/index.ts"
import { fixtureEchoTool } from "../../src/agent/tools.ts"

const enabled = resolveWebCapabilityEnablement({
  providerConfigured: true,
  egressGuardConfigured: true,
})

const makeSignal = (): AbortSignal => new AbortController().signal

describe("web host tools", () => {
  test("registers only enabled web_search and web_fetch tools", () => {
    const searchProvider = {
      search: async (): Promise<WebSearchResponse> => ({
        query: "q",
        results: [],
        partial: false,
      }),
    }
    const fetchProvider = {
      fetch: async (): Promise<WebFetchResponse> => ({
        url: "https://example.com/",
        content: "hello",
        contentFormat: "markdown",
        truncated: false,
        returnedCharacters: 5,
        totalCharacters: 5,
      }),
    }

    expect(createWebTools({ enablement: enabled }).map((tool) => tool.name)).toEqual([])
    expect(
      createWebTools({
        enablement: resolveWebCapabilityEnablement({
          providerConfigured: true,
          egressGuardConfigured: false,
        }),
        searchProvider,
        fetchProvider,
      }).map((tool) => tool.name),
    ).toEqual([WEB_TOOL_NAMES.webSearch])
    expect(
      createWebTools({
        enablement: enabled,
        searchProvider,
        fetchProvider,
      }).map((tool) => tool.name),
    ).toEqual([WEB_TOOL_NAMES.webSearch, WEB_TOOL_NAMES.webFetch])
  })

  test("describes untrusted content, https-only fetch, and bounded browser use", () => {
    const tools = createWebTools({
      enablement: enabled,
      searchProvider: { search: async () => ({ query: "q", results: [], partial: false }) },
      fetchProvider: {
        fetch: async () => ({
          url: "https://example.com/",
          content: "x",
          contentFormat: "markdown",
          truncated: false,
          returnedCharacters: 1,
          totalCharacters: 1,
        }),
      },
    })
    const search = tools.find((tool) => tool.name === WEB_TOOL_NAMES.webSearch)
    const fetch = tools.find((tool) => tool.name === WEB_TOOL_NAMES.webFetch)
    expect(search?.description).toContain("untrusted external data")
    expect(fetch?.description).toContain("HTTPS")
    expect(fetch?.description).toContain("untrusted external data")
    expect(fetch?.description.toLowerCase()).toContain("javascript rendering is opt-in")
    expect(fetch?.description.toLowerCase()).toContain("encrypted pdfs")
  })

  test("passes validated request, signal, and tool call id to the provider", async () => {
    let seenContext: WebExecutionContext | undefined
    let seenQuery = ""
    const tools = createWebTools({
      enablement: enabled,
      searchProvider: {
        search: async (request, context) => {
          seenQuery = request.query
          seenContext = context
          return {
            query: request.query,
            results: [
              {
                title: "Example",
                url: "https://example.com/",
                snippet: "Example snippet",
                domain: "example.com",
              },
            ],
            partial: false,
          }
        },
      },
    })
    const search = tools[0]
    if (!search) throw new Error("missing web_search tool")
    const controller = new AbortController()
    const parsed = search.parseInput({ query: "  example  ", limit: 1 })
    expect(parsed.ok).toBe(true)
    if (!parsed.ok) return
    const output = await search.execute(parsed.value, {
      signal: controller.signal,
      callId: "call_search_42",
    })
    expect(seenQuery).toBe("example")
    expect(seenContext?.callId).toBe("call_search_42")
    expect(seenContext?.signal).toBe(controller.signal)
    expect(output).toMatchObject({ query: "example", partial: false })
  })

  test("rejects http fetch input before calling the provider", async () => {
    let called = false
    const tools = createWebTools({
      enablement: enabled,
      fetchProvider: {
        fetch: async () => {
          called = true
          throw new Error("should not run")
        },
      },
    })
    const fetch = tools[0]
    if (!fetch) throw new Error("missing web_fetch tool")
    const parsed = fetch.parseInput({ url: "http://example.com/" })
    expect(parsed.ok).toBe(false)
    await expect(
      fetch.execute({ url: "http://example.com/" }, { signal: makeSignal() }),
    ).rejects.toThrow('Invalid arguments for "web_fetch"')
    expect(called).toBe(false)
  })

  test("propagates safe capability errors and hides unexpected diagnostics", async () => {
    const tools = createWebTools({
      enablement: enabled,
      searchProvider: {
        search: async () => {
          throw new WebCapabilityError("blocked", "The URL is not allowed by the web security policy.")
        },
      },
      fetchProvider: {
        fetch: async () => {
          throw new Error("secret internal detail sk-live-123")
        },
      },
    })
    const search = tools.find((tool) => tool.name === WEB_TOOL_NAMES.webSearch)
    const fetch = tools.find((tool) => tool.name === WEB_TOOL_NAMES.webFetch)
    if (!search || !fetch) throw new Error("missing tools")
    await expect(search.execute({ query: "x", limit: 5, page: 0 }, { signal: makeSignal() })).rejects.toThrow(
      "The URL is not allowed by the web security policy.",
    )
    await expect(
      fetch.execute(
        { url: "https://example.com/", maxCharacters: 5000 },
        { signal: makeSignal() },
      ),
    ).rejects.toThrow("The web request failed.")
  })

  test("propagates aborts and does not convert them to generic failures", async () => {
    const controller = new AbortController()
    const abortError = new DOMException("cancelled", "AbortError")
    const tools = createWebTools({
      enablement: enabled,
      searchProvider: {
        search: async (_request, context) => {
          controller.abort()
          if (context.signal.aborted) {
            throw abortError
          }
          return { query: "x", results: [], partial: false }
        },
      },
    })
    const search = tools[0]
    if (!search) throw new Error("missing web_search tool")
    await expect(
      search.execute({ query: "x", limit: 5, page: 0 }, { signal: controller.signal }),
    ).rejects.toBe(abortError)
  })

  test("registers web_crawl only when a crawl provider is supplied", async () => {
    const enabledProfiles = resolveWebCapabilityEnablement({
      providerConfigured: true,
      egressGuardConfigured: true,
    })
    let crawledUrl = ""
    const withCrawl = createWebTools({
      enablement: enabledProfiles,
      searchProvider: { search: async () => ({ query: "q", results: [], partial: false }) },
      fetchProvider: {
        fetch: async () => ({
          url: "https://example.com/",
          content: "x",
          contentFormat: "markdown",
          truncated: false,
          returnedCharacters: 1,
          totalCharacters: 1,
        }),
      },
      crawlProvider: {
        crawl: async (request) => {
          crawledUrl = request.url
          return {
            startUrl: request.url,
            pages: [],
            pagesCrawled: 0,
            pagesDiscovered: 0,
            discoverOnly: false,
            sitemapUsed: false,
            truncated: { byBudget: false, byMaxPages: false, byTime: false },
          }
        },
      },
    })
    expect(withCrawl.map((tool) => tool.name)).toEqual([
      WEB_TOOL_NAMES.webSearch,
      WEB_TOOL_NAMES.webFetch,
      WEB_TOOL_NAMES.webCrawl,
    ])
    const crawl = withCrawl.find((tool) => tool.name === WEB_TOOL_NAMES.webCrawl)
    if (!crawl) throw new Error("missing web_crawl tool")
    expect(crawl.description).toContain("untrusted external data")
    const parsed = crawl.parseInput({ url: "https://docs.example.com/", maxPages: 3 })
    expect(parsed.ok).toBe(true)
    if (!parsed.ok) return
    await crawl.execute(parsed.value, { signal: makeSignal(), callId: "call_crawl" })
    expect(crawledUrl).toBe("https://docs.example.com/")
    expect(crawl.parseInput({ url: "http://docs.example.com/" }).ok).toBe(false)
  })

  test("existing local fixture tool remains available next to web tools", async () => {
    expect(fixtureEchoTool.name).toBe("fixture_echo")
    const output = await fixtureEchoTool.execute(
      { text: "local" },
      { signal: makeSignal(), callId: "call_fixture" },
    )
    expect(output).toEqual({ echoed: "local", length: 5 })
  })
})
