import {
  WEB_EXTRACTION_FORMATS,
  WEB_FRESHNESS_VALUES,
  WEB_LIMITS,
  WEB_RENDER_MODES,
  WEB_SITEMAP_MODES,
} from "./contracts.ts"

const nullableString = (maxLength: number) => ({
  anyOf: [
    { type: "string", minLength: 1, maxLength },
    { type: "null" },
  ],
})

const nullableStringArray = (maxItems: number, itemMaxLength: number) => ({
  anyOf: [
    {
      type: "array",
      minItems: 1,
      maxItems,
      items: { type: "string", minLength: 1, maxLength: itemMaxLength },
    },
    { type: "null" },
  ],
})

export const webSearchInputSchema = {
  type: "object",
  additionalProperties: false,
  required: ["query"],
  properties: {
    query: {
      type: "string",
      minLength: 1,
      maxLength: WEB_LIMITS.queryMaxLength,
      description: "Search query text (1-400 characters).",
    },
    limit: {
      type: "integer",
      minimum: 1,
      maximum: WEB_LIMITS.searchResultsMax,
      description: "Maximum number of results to return (1-10, default 5).",
    },
    page: {
      type: "integer",
      minimum: 0,
      maximum: WEB_LIMITS.searchPageMax,
      description: "Zero-based results page (0-10, default 0).",
    },
    language: {
      ...nullableString(WEB_LIMITS.languageMaxLength),
      description: "Optional language hint such as 'en' or 'en-US'.",
    },
    region: {
      ...nullableString(WEB_LIMITS.regionMaxLength),
      description: "Optional region hint such as 'us' or 'gb'.",
    },
    location: {
      ...nullableString(WEB_LIMITS.locationMaxLength),
      description: "Optional geo hint such as 'US' or 'London, UK'.",
    },
    site: {
      ...nullableString(WEB_LIMITS.siteMaxLength),
      description: "Optional site domain filter such as 'example.com'.",
    },
    excludeSites: {
      ...nullableStringArray(WEB_LIMITS.excludeSitesMax, WEB_LIMITS.siteMaxLength),
      description: "Optional domains to exclude (up to 5).",
    },
    freshness: {
      anyOf: [
        { type: "string", enum: [...WEB_FRESHNESS_VALUES] },
        { type: "null" },
      ],
      description: "Optional recency filter: day, week, month, or year.",
    },
  },
} as const

export const webFetchInputSchema = {
  type: "object",
  additionalProperties: false,
  properties: {
    url: {
      type: "string",
      minLength: 1,
      maxLength: WEB_LIMITS.urlMaxLength,
      pattern: "^https://",
      description:
        "Public HTTPS URL to fetch. http, credentials, and non-web schemes are rejected. Provide exactly one of url or urls.",
    },
    urls: {
      type: "array",
      minItems: 1,
      maxItems: WEB_LIMITS.bulkUrlsMax,
      items: {
        type: "string",
        minLength: 1,
        maxLength: WEB_LIMITS.urlMaxLength,
        pattern: "^https://",
      },
      description: "Up to 4 public HTTPS URLs to fetch together, each returned separately.",
    },
    maxCharacters: {
      type: "integer",
      minimum: WEB_LIMITS.fetchCharactersMin,
      maximum: WEB_LIMITS.fetchCharactersMax,
      description: "Maximum extracted characters to return per URL (500-50000, default 20000).",
    },
    format: {
      anyOf: [
        { type: "string", enum: [...WEB_EXTRACTION_FORMATS] },
        { type: "null" },
      ],
      description: "Extraction format: markdown (default), text, article, or structured.",
    },
    cssSelector: {
      ...nullableString(WEB_LIMITS.cssSelectorMaxLength),
      description: "Optional CSS selector that narrows extracted content, for example 'article' or 'main'.",
    },
    focus: {
      ...nullableString(WEB_LIMITS.focusMaxLength),
      description:
        "Optional question or keywords. Only the blocks relevant to this text are returned, which keeps long pages small. Re-send the same focus when paging with offset.",
    },
    offset: {
      type: "integer",
      minimum: 0,
      maximum: WEB_LIMITS.offsetMax,
      description: "Character offset to continue from when a previous fetch reported truncated content.",
    },
    render: {
      anyOf: [
        { type: "string", enum: [...WEB_RENDER_MODES] },
        { type: "null" },
      ],
      description:
        "Fetch strategy: http (default, fast) or browser (renders JavaScript for dynamic pages; requires the browser capability).",
    },
    includeLinks: {
      type: "boolean",
      description: "When true, include the page's classified outgoing links and primary source hint.",
    },
    pdfPages: {
      ...nullableString(WEB_LIMITS.pdfPagesMaxLength),
      description: "For PDFs only: page ranges such as '3' or '1-5,9-12'. Omit for the whole document.",
    },
  },
} as const

export const webCrawlInputSchema = {
  type: "object",
  additionalProperties: false,
  required: ["url"],
  properties: {
    url: {
      type: "string",
      minLength: 1,
      maxLength: WEB_LIMITS.urlMaxLength,
      pattern: "^https://",
      description: "Public HTTPS starting URL. The crawl stays on this host.",
    },
    focus: {
      ...nullableString(WEB_LIMITS.focusMaxLength),
      description:
        "Optional question or keywords. Pages and blocks relevant to this text are ranked first and kept.",
    },
    maxPages: {
      type: "integer",
      minimum: 1,
      maximum: WEB_LIMITS.crawlPagesMax,
      description: `Maximum pages to return (1-${WEB_LIMITS.crawlPagesMax}, default 5).`,
    },
    maxDepth: {
      type: "integer",
      minimum: 0,
      maximum: WEB_LIMITS.crawlDepthMax,
      description: `Maximum link depth from the starting URL (0-${WEB_LIMITS.crawlDepthMax}, default 1).`,
    },
    pathInclude: {
      ...nullableStringArray(WEB_LIMITS.crawlPathFilterMax, WEB_LIMITS.crawlPathEntryMaxLength),
      description: "Optional path prefixes to keep, such as ['/docs', '/api'].",
    },
    pathExclude: {
      ...nullableStringArray(WEB_LIMITS.crawlPathFilterMax, WEB_LIMITS.crawlPathEntryMaxLength),
      description: "Optional path prefixes to skip, such as ['/login', '/blog'].",
    },
    discoverOnly: {
      type: "boolean",
      description: "When true, return the URL map only, with no page content.",
    },
    sitemap: {
      anyOf: [
        { type: "string", enum: [...WEB_SITEMAP_MODES] },
        { type: "null" },
      ],
      description:
        "Sitemap discovery: off (default, follow links), auto (use a sitemap when present), or only (map sitemap URLs without crawling).",
    },
    maxTotalCharacters: {
      type: "integer",
      minimum: WEB_LIMITS.crawlTotalCharactersMin,
      maximum: WEB_LIMITS.crawlTotalCharactersMax,
      description: `Total character budget across all returned pages (${WEB_LIMITS.crawlTotalCharactersMin}-${WEB_LIMITS.crawlTotalCharactersMax}, default ${WEB_LIMITS.crawlTotalCharactersDefault}).`,
    },
  },
} as const
