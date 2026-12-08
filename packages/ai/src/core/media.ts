import { FileSystem } from "@effect/platform"
import * as HttpClientRequest from "@effect/platform/HttpClientRequest"
import { Effect, FiberRef, Runtime, Schema, Stream } from "effect"
import { AIError, InvalidRequest, UnsupportedOperation, toAIError } from "./errors.ts"
import {
  activeProviderOriginRef,
  fetchMiddlewareToHttpMiddleware,
  RequestExecutorTag,
  scopedMiddlewareRef,
  type FetchMiddleware,
  type HttpMiddleware,
} from "./transport.ts"

export const BytesSourceSchema = Schema.Struct({
  type: Schema.Literal("bytes"),
  bytes: Schema.Uint8ArrayFromSelf,
  mediaType: Schema.String,
})

export const Base64SourceSchema = Schema.Struct({
  type: Schema.Literal("base64"),
  data: Schema.String,
  mediaType: Schema.String,
})

export const UrlSourceSchema = Schema.Struct({
  type: Schema.Literal("url"),
  url: Schema.String,
  mediaType: Schema.optionalWith(Schema.String, { exact: true }),
})

export const RefSourceSchema = Schema.Struct({
  type: Schema.Literal("ref"),
  provider: Schema.String,
  id: Schema.String,
  mediaType: Schema.optionalWith(Schema.String, { exact: true }),
})

export const FileSourceSchema = Schema.Struct({
  type: Schema.Literal("file"),
  path: Schema.String,
  mediaType: Schema.optionalWith(Schema.String, { exact: true }),
})

export const MediaSourceSchema = Schema.Union(
  BytesSourceSchema,
  Base64SourceSchema,
  UrlSourceSchema,
  RefSourceSchema,
  FileSourceSchema,
)

export type MediaSource = Schema.Schema.Type<typeof MediaSourceSchema>

export const sniffMediaType = (bytes: Uint8Array, fallback = "application/octet-stream"): string => {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) {
    return "image/png"
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return "image/jpeg"
  }
  if (bytes.length >= 6 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38) {
    return "image/gif"
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return "image/webp"
  }
  if (bytes.length >= 4 && bytes[0] === 0x25 && bytes[1] === 0x50 && bytes[2] === 0x44 && bytes[3] === 0x46) {
    return "application/pdf"
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x41 &&
    bytes[10] === 0x56 &&
    bytes[11] === 0x45
  ) {
    return "audio/wav"
  }
  if (
    (bytes.length >= 3 && bytes[0] === 0x49 && bytes[1] === 0x44 && bytes[2] === 0x33) ||
    (bytes.length >= 2 && bytes[0] === 0xff && (bytes[1] ?? 0 & 0xe0) === 0xe0)
  ) {
    return "audio/mpeg"
  }
  if (bytes.length >= 8 && bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) {
    return "video/mp4"
  }
  if (bytes.length >= 4 && bytes[0] === 0x1a && bytes[1] === 0x45 && bytes[2] === 0xdf && bytes[3] === 0xa3) {
    return "video/webm"
  }
  return fallback
}

const decodeBase64Strict = (encoded: string): Uint8Array => {
  const cleaned = encoded.replace(/\s+/g, "")
  if (cleaned.length === 0 || cleaned.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(cleaned)) {
    throw new AIError({
      reason: new InvalidRequest({ message: "Invalid base64 media payload", parameter: "data" }),
    })
  }
  return new Uint8Array(Buffer.from(cleaned, "base64"))
}

const encodeBase64 = (bytes: Uint8Array): string => Buffer.from(bytes).toString("base64")

const FETCH_MW_TAG = Symbol.for("@openagent/ai/fetch-middleware")

const resolveExplicitMiddleware = (mw: unknown): HttpMiddleware | undefined => {
  if (typeof mw !== "function") {
    return undefined
  }
  if (FETCH_MW_TAG in mw) {
    return fetchMiddlewareToHttpMiddleware(mw as unknown as FetchMiddleware)
  }
  return mw as HttpMiddleware
}

export const tagFetchMiddleware = (mw: FetchMiddleware): FetchMiddleware => {
  Object.defineProperty(mw, FETCH_MW_TAG, { value: true, enumerable: false, configurable: true })
  return mw
}

const composeHttpMiddleware = (middlewares: ReadonlyArray<HttpMiddleware>): HttpMiddleware | undefined => {
  if (middlewares.length === 0) {
    return undefined
  }
  return middlewares.reduceRight<HttpMiddleware>(
    (acc, mw) => (req, next) => mw(req, (nextReq) => acc(nextReq, next)),
    (req, next) => next(req),
  )
}

export interface MediaAssetInit {
  readonly source: MediaSource
  readonly mediaType?: string
  readonly middleware?: HttpMiddleware | FetchMiddleware
  readonly origin?: string
}

export class MediaAsset {
  readonly source: MediaSource
  readonly mediaType: string
  readonly middleware?: HttpMiddleware | FetchMiddleware
  readonly origin?: string

  private cachedBytes: Uint8Array | undefined
  private inFlight: Promise<Uint8Array> | undefined

  constructor(init: MediaAssetInit) {
    this.source = init.source
    this.mediaType = init.mediaType ?? ("mediaType" in init.source && init.source.mediaType ? init.source.mediaType : "application/octet-stream")
    if (init.middleware !== undefined) {
      this.middleware = init.middleware
    }
    if (init.origin !== undefined) {
      this.origin = init.origin
    }
  }

  private resolveBytesEffect(): Effect.Effect<Uint8Array, AIError, RequestExecutorTag> {
    return Effect.suspend(() => {
      if (this.cachedBytes !== undefined) {
        return Effect.succeed(this.cachedBytes)
      }
      if (this.inFlight !== undefined) {
        return Effect.tryPromise({
          try: () => this.inFlight as Promise<Uint8Array>,
          catch: (error) => toAIError(error),
        })
      }

      const source = this.source
      if (source.type === "bytes") {
        this.cachedBytes = source.bytes
        return Effect.succeed(source.bytes)
      }
      if (source.type === "base64") {
        return Effect.try({
          try: () => {
            const decoded = decodeBase64Strict(source.data)
            this.cachedBytes = decoded
            return decoded
          },
          catch: (error) => toAIError(error),
        })
      }
      if (source.type === "ref") {
        return Effect.fail(
          new AIError({
            reason: new UnsupportedOperation({
              message: `Cannot resolve bytes from provider media ref (${source.provider}:${source.id})`,
              operation: "Media.bytes",
            }),
          }),
        )
      }
      if (source.type === "file") {
        return Effect.gen(this, function* () {
          const maybeFs = yield* Effect.serviceOption(FileSystem.FileSystem)
          if (maybeFs._tag === "Some") {
            const data = yield* maybeFs.value.readFile(source.path).pipe(Effect.mapError((err) => toAIError(err)))
            this.cachedBytes = data
            return data
          }
          const data = yield* Effect.tryPromise({
            try: async () => {
              const fsPromises = await import("node:fs/promises")
              const buf = await fsPromises.readFile(source.path)
              return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
            },
            catch: (err) => toAIError(err),
          })
          this.cachedBytes = data
          return data
        })
      }

      // source.type === "url"
      return Effect.gen(this, function* () {
        const executor = yield* RequestExecutorTag
        const runtime = yield* Effect.runtime<never>()
        const req = HttpClientRequest.get(source.url)
        const explicitMw = resolveExplicitMiddleware(this.middleware)

        if (this.inFlight !== undefined) {
          return yield* Effect.tryPromise({
            try: () => this.inFlight as Promise<Uint8Array>,
            catch: (error) => toAIError(error),
          })
        }

        const downloadPromise = Runtime.runPromise(runtime)(
          Effect.gen(this, function* () {
            const response = yield* executor.execute(req, {
              // Security invariant: never attach active call-scoped middleware to third-party Media.url downloads
              bypassScopedMiddleware: true,
              ...(explicitMw !== undefined ? { explicitMiddleware: explicitMw } : {}),
            })

            if (response.status >= 400) {
              return yield* Effect.fail(
                new AIError({
                  details: {
                    kind: response.status === 401 || response.status === 403 ? "auth" : "provider",
                    status: response.status,
                  },
                  message: `Failed to fetch media URL (${response.status}): ${source.url}`,
                }),
              )
            }

            const ab = yield* response.arrayBuffer.pipe(Effect.mapError((err) => toAIError(err)))
            const bytes = new Uint8Array(ab)
            this.cachedBytes = bytes
            return bytes
          }),
        )

        this.inFlight = downloadPromise
        try {
          return yield* Effect.tryPromise({
            try: () => downloadPromise,
            catch: (err) => toAIError(err),
          })
        } finally {
          this.inFlight = undefined
        }
      })
    })
  }

  /** @internal single-flight helper used by Promise facade without FileSystem */
  async resolveBytesWithFetch(
    fetcher: typeof globalThis.fetch,
    executorMiddleware?: FetchMiddleware,
  ): Promise<Uint8Array> {
    if (this.cachedBytes !== undefined) {
      return this.cachedBytes
    }
    if (this.inFlight !== undefined) {
      return this.inFlight
    }

    const work = (async (): Promise<Uint8Array> => {
      try {
        const source = this.source
        if (source.type === "bytes") {
          this.cachedBytes = source.bytes
          return source.bytes
        }
        if (source.type === "base64") {
          const decoded = decodeBase64Strict(source.data)
          this.cachedBytes = decoded
          return decoded
        }
        if (source.type === "ref") {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: `Cannot resolve bytes from provider media ref (${source.provider}:${source.id})`,
              operation: "Media.bytes",
            }),
          })
        }
        if (source.type === "file") {
          const fsPromises = await import("node:fs/promises")
          const buf = await fsPromises.readFile(source.path)
          const bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
          this.cachedBytes = bytes
          return bytes
        }

        // URL fetch: apply executor-wide middleware + explicit/provider-origin asset middleware only
        const callFetch = async (req: Request): Promise<Response> => {
          const assetMw = this.middleware as FetchMiddleware | undefined
          if (assetMw !== undefined && typeof assetMw === "function") {
            return assetMw(req, (r) => fetcher(r))
          }
          return fetcher(req)
        }

        const req = new Request(source.url, { method: "GET" })
        const res = executorMiddleware ? await executorMiddleware(req, callFetch) : await callFetch(req)
        if (!res.ok) {
          throw new AIError({
            details: {
              kind: res.status === 401 || res.status === 403 ? "auth" : "provider",
              status: res.status,
            },
            message: `Failed to fetch media URL (${res.status}): ${source.url}`,
          })
        }
        const ab = await res.arrayBuffer()
        const bytes = new Uint8Array(ab)
        this.cachedBytes = bytes
        return bytes
      } catch (error: unknown) {
        throw toAIError(error)
      } finally {
        this.inFlight = undefined
      }
    })()

    this.inFlight = work
    return work
  }

  bytes(): Effect.Effect<Uint8Array, AIError, RequestExecutorTag> {
    return this.resolveBytesEffect()
  }

  base64(): Effect.Effect<string, AIError, RequestExecutorTag> {
    return this.bytes().pipe(Effect.map((data) => encodeBase64(data)))
  }

  dataUrl(): Effect.Effect<string, AIError, RequestExecutorTag> {
    return this.bytes().pipe(
      Effect.map((data) => {
        const mime = this.mediaType === "application/octet-stream" ? sniffMediaType(data, this.mediaType) : this.mediaType
        return `data:${mime};base64,${encodeBase64(data)}`
      }),
    )
  }

  materialize(): Effect.Effect<MediaAsset, AIError, RequestExecutorTag> {
    return this.bytes().pipe(
      Effect.map((data) => {
        const mime = this.mediaType === "application/octet-stream" ? sniffMediaType(data, this.mediaType) : this.mediaType
        return Media.bytes(data, mime)
      }),
    )
  }

  stream(chunkSize = 65_536): Stream.Stream<Uint8Array, AIError, RequestExecutorTag> {
    return Stream.unwrap(
      this.bytes().pipe(
        Effect.map((data) => {
          const chunks: Array<Uint8Array> = []
          for (let offset = 0; offset < data.byteLength; offset += chunkSize) {
            chunks.push(data.subarray(offset, Math.min(offset + chunkSize, data.byteLength)))
          }
          return Stream.fromIterable(chunks)
        }),
      ),
    )
  }

  toJSON(): Record<string, unknown> {
    return {
      source: this.source,
      mediaType: this.mediaType,
      ...(this.origin !== undefined ? { origin: this.origin } : {}),
    }
  }
}

export const MediaAssetSchema: Schema.Schema<MediaAsset> = Schema.declare(
  (value): value is MediaAsset => value instanceof MediaAsset,
  { identifier: "MediaAsset" },
)

/** Captures active provider call middleware if a returned URL shares the provider's origin. */
export const attachOriginMiddlewareEffect = (
  url: string,
  mediaType?: string,
): Effect.Effect<MediaAsset> =>
  Effect.gen(function* () {
    const providerOrigin = yield* FiberRef.get(activeProviderOriginRef)
    const scoped = yield* FiberRef.get(scopedMiddlewareRef)
    let urlOrigin: string | undefined
    try {
      urlOrigin = new URL(url).origin
    } catch (error: unknown) {
      void error
      urlOrigin = undefined
    }
    const matchesOrigin = providerOrigin !== undefined && urlOrigin === providerOrigin
    const combined = matchesOrigin ? composeHttpMiddleware(scoped) : undefined
    return new MediaAsset({
      source: {
        type: "url",
        url,
        ...(mediaType !== undefined ? { mediaType } : {}),
      },
      ...(mediaType !== undefined ? { mediaType } : {}),
      ...(matchesOrigin && urlOrigin !== undefined ? { origin: urlOrigin } : {}),
      ...(combined !== undefined ? { middleware: combined } : {}),
    })
  })

export const Media = {
  Source: MediaSourceSchema,
  Asset: MediaAssetSchema,
  bytes: (data: Uint8Array | ArrayBuffer, mediaType?: string): MediaAsset => {
    const u8 = data instanceof Uint8Array ? data : new Uint8Array(data)
    const resolvedType = mediaType ?? sniffMediaType(u8)
    return new MediaAsset({
      source: { type: "bytes", bytes: u8, mediaType: resolvedType },
      mediaType: resolvedType,
    })
  },
  base64: (data: string, mediaType?: string): MediaAsset => {
    const trimmed = data.trim()
    let resolvedType = mediaType
    if (resolvedType === undefined) {
      try {
        resolvedType = sniffMediaType(decodeBase64Strict(trimmed))
      } catch (error: unknown) {
        void error
        resolvedType = "application/octet-stream"
      }
    }
    return new MediaAsset({
      source: { type: "base64", data: trimmed, mediaType: resolvedType },
      mediaType: resolvedType,
    })
  },
  url: (
    url: string,
    options?: { readonly mediaType?: string; readonly middleware?: HttpMiddleware | FetchMiddleware; readonly origin?: string },
  ): MediaAsset =>
    new MediaAsset({
      source: {
        type: "url",
        url,
        ...(options?.mediaType !== undefined ? { mediaType: options.mediaType } : {}),
      },
      ...(options?.mediaType !== undefined ? { mediaType: options.mediaType } : {}),
      ...(options?.middleware !== undefined ? { middleware: options.middleware } : {}),
      ...(options?.origin !== undefined ? { origin: options.origin } : {}),
    }),
  ref: (provider: string, id: string, options?: { readonly mediaType?: string }): MediaAsset =>
    new MediaAsset({
      source: {
        type: "ref",
        provider,
        id,
        ...(options?.mediaType !== undefined ? { mediaType: options.mediaType } : {}),
      },
      ...(options?.mediaType !== undefined ? { mediaType: options.mediaType } : {}),
    }),
  fromDataUrl: (dataUrl: string): MediaAsset => {
    const match = /^data:([^;,]+)?(?:;base64)?,(.*)$/i.exec(dataUrl)
    if (!match) {
      throw new AIError({
        reason: new InvalidRequest({ message: "Invalid data URL format", parameter: "dataUrl" }),
      })
    }
    const mime = match[1] ?? "application/octet-stream"
    const payload = match[2] ?? ""
    if (dataUrl.toLowerCase().includes(";base64,")) {
      return Media.base64(payload, mime)
    }
    const bytes = new TextEncoder().encode(decodeURIComponent(payload))
    return Media.bytes(bytes, mime)
  },
  file: (
    path: string,
    options?: { readonly mediaType?: string },
  ): Effect.Effect<MediaAsset, AIError, FileSystem.FileSystem> =>
    Effect.gen(function* () {
      const fs = yield* FileSystem.FileSystem
      const data = yield* fs.readFile(path).pipe(Effect.mapError((err) => toAIError(err)))
      const resolvedType = options?.mediaType ?? sniffMediaType(data)
      return Media.bytes(data, resolvedType)
    }),
  write: (
    asset: MediaAsset,
    path: string,
  ): Effect.Effect<void, AIError, FileSystem.FileSystem | RequestExecutorTag> =>
    Effect.gen(function* () {
      const fs = yield* FileSystem.FileSystem
      const data = yield* asset.bytes()
      yield* fs.writeFile(path, data).pipe(Effect.mapError((err) => toAIError(err)))
    }),
  image: (
    input: MediaAsset | Uint8Array | ArrayBuffer | string,
    mediaType?: string,
  ): MediaAsset => {
    if (input instanceof MediaAsset) {
      if (
        input.mediaType !== "application/octet-stream" &&
        !input.mediaType.startsWith("image/")
      ) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Expected image media asset, received ${input.mediaType}`,
            parameter: "image",
          }),
        })
      }
      return input
    }
    if (input instanceof Uint8Array || input instanceof ArrayBuffer) {
      return Media.bytes(input, mediaType)
    }
    if (input.startsWith("data:")) {
      return Media.fromDataUrl(input)
    }
    if (input.startsWith("http://") || input.startsWith("https://")) {
      return Media.url(input, mediaType !== undefined ? { mediaType } : undefined)
    }
    return Media.base64(input, mediaType)
  },
} as const

export type MediaAssetType = MediaAsset
