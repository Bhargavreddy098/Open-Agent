import { createHash, randomBytes } from "node:crypto"
import { SidecarRequestError } from "./model-resolver.ts"
import type { ProviderManager } from "./provider-manager.ts"
import type { VaultSecretPayload } from "./secret-vault.ts"
import type { AuthFlowStatus, ProviderConnectionRecord, ProviderConnectionStatus } from "./storage.ts"

export interface OAuthStartOptions {
  readonly clientId?: string
  readonly authorizeUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly timeoutMs?: number
}

export interface DeviceStartOptions {
  readonly clientId?: string
  readonly deviceAuthorizationUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly baseURL?: string
  readonly defaultModel?: string
}

export interface OAuthFlowSessionView {
  readonly flowId: string
  readonly providerId: string
  readonly authorizeUrl: string
  readonly redirectUri: string
  readonly status: AuthFlowStatus
  readonly error?: string
  readonly provider?: ProviderConnectionRecord
}

export interface DeviceFlowSessionView {
  readonly flowId: string
  readonly providerId: string
  readonly userCode: string
  readonly verificationUri: string
  readonly verificationUriComplete?: string
  readonly intervalSec: number
  readonly expiresAt: number
  readonly status: AuthFlowStatus
  readonly error?: string
  readonly provider?: ProviderConnectionRecord
}

interface InternalOAuthSession {
  readonly flowId: string
  readonly providerId: string
  readonly state: string
  readonly codeVerifier: string
  readonly authorizeUrl: string
  readonly redirectUri: string
  readonly clientId: string
  readonly tokenUrl: string
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly createdAt: number
  readonly priorStatus: ProviderConnectionStatus
  readonly priorLastError?: string
  status: AuthFlowStatus
  error?: string
  provider?: ProviderConnectionRecord
  closeListener: (immediate?: boolean) => void
  timeoutHandle?: ReturnType<typeof setTimeout> | undefined
}

interface InternalDeviceSession {
  readonly flowId: string
  readonly providerId: string
  readonly userCode: string
  readonly verificationUri: string
  readonly verificationUriComplete?: string
  intervalSec: number
  readonly expiresAt: number
  readonly priorStatus: ProviderConnectionStatus
  readonly priorLastError?: string
  status: AuthFlowStatus
  error?: string
  provider?: ProviderConnectionRecord
  readonly controller: AbortController
}

const isValidOAuthEndpointUrl = (raw: string): boolean => {
  try {
    const parsed = new URL(raw)
    if (parsed.protocol === "https:") {
      return parsed.hostname.length > 0
    }
    if (parsed.protocol === "http:") {
      return parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost"
    }
    return false
  } catch (err: unknown) {
    void err
    return false
  }
}

const escapeHtml = (value: string): string =>
  value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")

const parseTokenResponse = async (response: Response): Promise<VaultSecretPayload> => {
  const json = (await response.json()) as {
    readonly access_token?: unknown
    readonly refresh_token?: unknown
    readonly expires_in?: unknown
    readonly token_type?: unknown
    readonly error?: unknown
    readonly error_description?: unknown
  }

  if (!response.ok || typeof json.access_token !== "string" || json.access_token.length === 0) {
    const code = typeof json.error === "string" ? json.error : `HTTP_${response.status}`
    const desc =
      typeof json.error_description === "string" ? json.error_description : `OAuth token request failed (${code})`
    throw new SidecarRequestError(response.status === 401 ? 401 : 400, code, desc)
  }

  const expiresInSec =
    typeof json.expires_in === "number" && Number.isFinite(json.expires_in) && json.expires_in > 0
      ? json.expires_in
      : undefined

  return {
    accessToken: json.access_token,
    ...(typeof json.refresh_token === "string" && json.refresh_token.length > 0
      ? { refreshToken: json.refresh_token }
      : {}),
    ...(expiresInSec !== undefined ? { expiresAt: Date.now() + expiresInSec * 1000 } : {}),
    ...(typeof json.token_type === "string" && json.token_type.length > 0
      ? { tokenType: json.token_type }
      : {}),
  }
}

/**
 * Implements OAuth 2.0 PKCE loopback callback flows, Device Authorization Grant polling/cancel,
 * and single-flight 60-second proactive token refresh.
 */
export class AuthWorkflowManager {
  private readonly providerManager: ProviderManager
  private readonly fetchImpl: typeof globalThis.fetch
  private readonly env: Readonly<Record<string, string | undefined>>
  private readonly oauthSessions = new Map<string, InternalOAuthSession>()
  private readonly deviceSessions = new Map<string, InternalDeviceSession>()
  private readonly refreshInFlight = new Map<string, Promise<VaultSecretPayload | null>>()

  constructor(options: {
    readonly providerManager: ProviderManager
    readonly fetchImpl?: typeof globalThis.fetch
    readonly env?: Readonly<Record<string, string | undefined>>
  }) {
    this.providerManager = options.providerManager
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch
    this.env = options.env ?? process.env

    this.providerManager.onDisconnect((providerId) => {
      this.cancelProviderFlows(providerId)
    })
    this.providerManager.setTokenRefresher((providerId, secret, record) =>
      this.refreshAccessToken(providerId, secret, record),
    )
  }

  private resolveOAuthMetadata(
    providerId: string,
    mode: "oauthPkce" | "deviceCode",
    overrides?: {
      readonly clientId?: string
      readonly authorizeUrl?: string
      readonly deviceAuthorizationUrl?: string
      readonly tokenUrl?: string
      readonly scopes?: ReadonlyArray<string>
    },
  ): {
    readonly clientId: string
    readonly authorizeUrl?: string
    readonly deviceAuthorizationUrl?: string
    readonly tokenUrl: string
    readonly scopes: ReadonlyArray<string>
  } {
    const def = this.providerManager.requireDefinition(providerId)
    if (!def.supportedAuthModes.includes(mode)) {
      throw new SidecarRequestError(
        400,
        "UNSUPPORTED_AUTH_MODE",
        `Provider "${providerId}" does not support ${mode}`,
      )
    }

    const desc = mode === "oauthPkce" ? def.authDescriptor?.oauthPkce : def.authDescriptor?.deviceCode
    const prefix = desc?.envPrefix ?? `OPENAGENT_${providerId.toUpperCase().replaceAll(/[^A-Z0-9]/g, "_")}_${mode === "oauthPkce" ? "OAUTH" : "DEVICE"}`
    const existingRecord = this.providerManager.getRecord(providerId)

    const clientId = overrides?.clientId ?? this.env[`${prefix}_CLIENT_ID`] ?? desc?.clientId ?? existingRecord.oauthClientId
    const tokenUrl = overrides?.tokenUrl ?? this.env[`${prefix}_TOKEN_URL`] ?? desc?.tokenUrl ?? existingRecord.oauthTokenUrl
    const authorizeUrl =
      mode === "oauthPkce"
        ? overrides?.authorizeUrl ??
          this.env[`${prefix}_AUTHORIZE_URL`] ??
          def.authDescriptor?.oauthPkce?.authorizeUrl
        : undefined
    const deviceAuthorizationUrl =
      mode === "deviceCode"
        ? overrides?.deviceAuthorizationUrl ??
          this.env[`${prefix}_DEVICE_URL`] ??
          def.authDescriptor?.deviceCode?.deviceAuthorizationUrl
        : undefined
    const envScopes = this.env[`${prefix}_SCOPES`]
    const scopes =
      overrides?.scopes ??
      (typeof envScopes === "string" && envScopes.trim().length > 0
        ? envScopes.trim().split(/\s+/)
        : desc?.scopes ?? [])

    if (!clientId || !tokenUrl) {
      throw new SidecarRequestError(
        400,
        "OAUTH_NOT_CONFIGURED",
        `OAuth ${mode} clientId and tokenUrl must be configured for provider "${providerId}"`,
      )
    }
    if (!isValidOAuthEndpointUrl(tokenUrl)) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "tokenUrl must use https:// or loopback http://")
    }
    if (mode === "oauthPkce" && (!authorizeUrl || !isValidOAuthEndpointUrl(authorizeUrl))) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "authorizeUrl is required and must use https:// or loopback http://",
      )
    }
    if (
      mode === "deviceCode" &&
      (!deviceAuthorizationUrl || !isValidOAuthEndpointUrl(deviceAuthorizationUrl))
    ) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "deviceAuthorizationUrl is required and must use https:// or loopback http://",
      )
    }

    return {
      clientId,
      tokenUrl,
      ...(authorizeUrl !== undefined ? { authorizeUrl } : {}),
      ...(deviceAuthorizationUrl !== undefined ? { deviceAuthorizationUrl } : {}),
      scopes,
    }
  }

  private resolvePriorState(providerId: string): {
    readonly status: ProviderConnectionStatus
    readonly lastError?: string
  } {
    for (const session of this.oauthSessions.values()) {
      if (session.providerId === providerId && session.status === "pending") {
        return {
          status: session.priorStatus,
          ...(session.priorLastError !== undefined ? { lastError: session.priorLastError } : {}),
        }
      }
    }
    for (const session of this.deviceSessions.values()) {
      if (session.providerId === providerId && session.status === "pending") {
        return {
          status: session.priorStatus,
          ...(session.priorLastError !== undefined ? { lastError: session.priorLastError } : {}),
        }
      }
    }
    const current = this.providerManager.getRecord(providerId)
    if (current.status === "connecting") {
      return {
        status: current.authMode !== "none" ? "connected" : "disconnected",
      }
    }
    return {
      status: current.status,
      ...(current.lastError !== undefined ? { lastError: current.lastError } : {}),
    }
  }

  async startOAuthPkce(
    providerId: string,
    options?: OAuthStartOptions,
  ): Promise<OAuthFlowSessionView> {
    const meta = this.resolveOAuthMetadata(providerId, "oauthPkce", options)
    const prior = this.resolvePriorState(providerId)
    this.cancelProviderFlows(providerId)

    const flowId = randomBytes(16).toString("hex")
    const state = randomBytes(16).toString("hex")
    const codeVerifier = randomBytes(32).toString("base64url")
    const codeChallenge = createHash("sha256").update(codeVerifier).digest("base64url")

    let session!: InternalOAuthSession
    let callbackServer!: ReturnType<typeof Bun.serve>

    const cleanupListener = (immediate = false): void => {
      if (session?.timeoutHandle !== undefined) {
        clearTimeout(session.timeoutHandle)
        session.timeoutHandle = undefined
      }
      try {
        void callbackServer?.stop(immediate)
      } catch (err: unknown) {
        void err
      }
    }

    callbackServer = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch: async (request: Request): Promise<Response> => {
        const reqUrl = new URL(request.url)
        if (reqUrl.pathname !== "/callback") {
          return new Response("Not Found", { status: 404 })
        }

        if (session.status !== "pending") {
          return new Response("OAuth flow is no longer active", {
            status: 410,
            headers: { "Content-Type": "text/plain; charset=utf-8" },
          })
        }

        const returnedState = reqUrl.searchParams.get("state")
        const oauthError = reqUrl.searchParams.get("error")
        const code = reqUrl.searchParams.get("code")

        if (returnedState !== session.state) {
          return new Response("Invalid OAuth state parameter", { status: 400 })
        }

        try {
          if (oauthError) {
            if (session.status !== "pending") {
              return new Response("OAuth flow is no longer active", {
                status: 410,
                headers: { "Content-Type": "text/plain; charset=utf-8" },
              })
            }
            const desc = reqUrl.searchParams.get("error_description") ?? oauthError
            session.status = "failed"
            session.error = desc
            this.providerManager.updateStatus(providerId, "error", { lastError: desc })
            return new Response(
              `<html><body><h1>Authentication failed</h1><p>${escapeHtml(desc)}</p></body></html>`,
              { status: 400, headers: { "Content-Type": "text/html; charset=utf-8" } },
            )
          }

          if (!code || code.trim().length === 0) {
            if (session.status !== "pending") {
              return new Response("OAuth flow is no longer active", {
                status: 410,
                headers: { "Content-Type": "text/plain; charset=utf-8" },
              })
            }
            session.status = "failed"
            session.error = "Missing authorization code"
            this.providerManager.updateStatus(providerId, "error", { lastError: session.error })
            return new Response("Missing authorization code", { status: 400 })
          }

          const tokenForm = new URLSearchParams({
            grant_type: "authorization_code",
            code: code.trim(),
            redirect_uri: session.redirectUri,
            client_id: session.clientId,
            code_verifier: session.codeVerifier,
          })

          const tokenResp = await this.fetchImpl(session.tokenUrl, {
            method: "POST",
            headers: {
              "Content-Type": "application/x-www-form-urlencoded",
              Accept: "application/json",
            },
            body: tokenForm.toString(),
          })

          if (session.status !== "pending") {
            return new Response("OAuth flow is no longer active", {
              status: 410,
              headers: { "Content-Type": "text/plain; charset=utf-8" },
            })
          }

          const secret = await parseTokenResponse(tokenResp)
          if (session.status !== "pending") {
            return new Response("OAuth flow is no longer active", {
              status: 410,
              headers: { "Content-Type": "text/plain; charset=utf-8" },
            })
          }

          const record = await this.providerManager.completeTokenConnection({
            providerId,
            authMode: "oauthPkce",
            secret,
            ...(session.baseURL !== undefined ? { baseURL: session.baseURL } : {}),
            ...(session.defaultModel !== undefined ? { defaultModel: session.defaultModel } : {}),
            oauthClientId: session.clientId,
            oauthTokenUrl: session.tokenUrl,
          })

          session.status = "authorized"
          session.provider = record
          return new Response(
            "<html><body><h1>Authentication complete</h1><p>You can close this window and return to OpenAgent.</p></body></html>",
            { status: 200, headers: { "Content-Type": "text/html; charset=utf-8" } },
          )
        } catch (error: unknown) {
          if (session.status !== "pending") {
            return new Response("OAuth flow is no longer active", {
              status: 410,
              headers: { "Content-Type": "text/plain; charset=utf-8" },
            })
          }
          const message = error instanceof Error ? error.message : "OAuth token exchange failed"
          session.status = "failed"
          session.error = message
          this.providerManager.updateStatus(providerId, "error", { lastError: message })
          return new Response(
            `<html><body><h1>Authentication failed</h1><p>${escapeHtml(message)}</p></body></html>`,
            { status: 500, headers: { "Content-Type": "text/html; charset=utf-8" } },
          )
        } finally {
          const t = setTimeout(() => cleanupListener(true), 25)
          if (typeof t === "object" && "unref" in t) {
            t.unref()
          }
        }
      },
    })

    const redirectUri = `http://127.0.0.1:${callbackServer.port}/callback`
    const authorize = new URL(meta.authorizeUrl!)
    authorize.searchParams.set("response_type", "code")
    authorize.searchParams.set("client_id", meta.clientId)
    authorize.searchParams.set("redirect_uri", redirectUri)
    authorize.searchParams.set("code_challenge", codeChallenge)
    authorize.searchParams.set("code_challenge_method", "S256")
    authorize.searchParams.set("state", state)
    if (meta.scopes.length > 0) {
      authorize.searchParams.set("scope", meta.scopes.join(" "))
    }

    session = {
      flowId,
      providerId,
      state,
      codeVerifier,
      authorizeUrl: authorize.toString(),
      redirectUri,
      clientId: meta.clientId,
      tokenUrl: meta.tokenUrl,
      ...(options?.baseURL !== undefined ? { baseURL: options.baseURL } : {}),
      ...(options?.defaultModel !== undefined ? { defaultModel: options.defaultModel } : {}),
      createdAt: Date.now(),
      priorStatus: prior.status,
      ...(prior.lastError !== undefined ? { priorLastError: prior.lastError } : {}),
      status: "pending",
      closeListener: (immediate = false) => cleanupListener(immediate),
    }

    const timeoutMs = options?.timeoutMs ?? 5 * 60_000
    session.timeoutHandle = setTimeout(() => {
      if (session.status === "pending") {
        session.status = "expired"
        session.error = "OAuth authorization timed out"
        this.providerManager.updateStatus(providerId, "error", { lastError: session.error })
        cleanupListener()
      }
    }, timeoutMs)
    if (typeof session.timeoutHandle === "object" && "unref" in session.timeoutHandle) {
      session.timeoutHandle.unref()
    }

    this.oauthSessions.set(flowId, session)
    this.providerManager.updateStatus(providerId, "connecting")
    return this.toOAuthView(session)
  }

  getOAuthStatus(providerId: string, flowId: string): OAuthFlowSessionView {
    const session = this.oauthSessions.get(flowId)
    if (!session || session.providerId !== providerId) {
      throw new SidecarRequestError(404, "AUTH_FLOW_NOT_FOUND", `OAuth flow "${flowId}" not found`)
    }
    return this.toOAuthView(session)
  }

  cancelOAuth(
    providerId: string,
    flowId?: string,
  ): { readonly cancelled: boolean; readonly provider: ProviderConnectionRecord } {
    this.providerManager.getRecord(providerId)
    let cancelledAny = false
    let restoredStatus: ProviderConnectionStatus | undefined
    let restoredError: string | undefined

    for (const session of this.oauthSessions.values()) {
      if (session.providerId === providerId && (flowId === undefined || session.flowId === flowId)) {
        if (session.status === "pending") {
          session.status = "cancelled"
          session.closeListener(false)
          cancelledAny = true
          restoredStatus = session.priorStatus
          restoredError = session.priorLastError
        }
      }
    }

    if (cancelledAny && restoredStatus !== undefined) {
      const current = this.providerManager.getRecord(providerId)
      if (current.status === "connecting") {
        this.providerManager.updateStatus(
          providerId,
          restoredStatus,
          restoredError !== undefined ? { lastError: restoredError } : undefined,
        )
      }
    }

    return {
      cancelled: cancelledAny,
      provider: this.providerManager.getRecord(providerId),
    }
  }

  async startDeviceAuth(
    providerId: string,
    options?: DeviceStartOptions,
  ): Promise<DeviceFlowSessionView> {
    const meta = this.resolveOAuthMetadata(providerId, "deviceCode", options)
    const prior = this.resolvePriorState(providerId)
    this.cancelProviderFlows(providerId)

    const bodyParams = new URLSearchParams({ client_id: meta.clientId })
    if (meta.scopes.length > 0) {
      bodyParams.set("scope", meta.scopes.join(" "))
    }

    const response = await this.fetchImpl(meta.deviceAuthorizationUrl!, {
      method: "POST",
      headers: {
        "Content-Type": "application/x-www-form-urlencoded",
        Accept: "application/json",
      },
      body: bodyParams.toString(),
    })

    if (!response.ok) {
      throw new SidecarRequestError(
        400,
        "DEVICE_AUTH_FAILED",
        `Device authorization endpoint returned HTTP ${response.status}`,
      )
    }

    const json = (await response.json()) as {
      readonly device_code?: unknown
      readonly user_code?: unknown
      readonly verification_uri?: unknown
      readonly verification_uri_complete?: unknown
      readonly expires_in?: unknown
      readonly interval?: unknown
    }

    if (
      typeof json.device_code !== "string" ||
      typeof json.user_code !== "string" ||
      typeof json.verification_uri !== "string"
    ) {
      throw new SidecarRequestError(400, "DEVICE_AUTH_FAILED", "Invalid device authorization payload")
    }

    const expiresInSec = typeof json.expires_in === "number" && json.expires_in > 0 ? json.expires_in : 600
    const intervalSec = typeof json.interval === "number" && json.interval > 0 ? json.interval : 5

    const flowId = randomBytes(16).toString("hex")
    const session: InternalDeviceSession = {
      flowId,
      providerId,
      userCode: json.user_code,
      verificationUri: json.verification_uri,
      ...(typeof json.verification_uri_complete === "string"
        ? { verificationUriComplete: json.verification_uri_complete }
        : {}),
      intervalSec,
      expiresAt: Date.now() + expiresInSec * 1000,
      priorStatus: prior.status,
      ...(prior.lastError !== undefined ? { priorLastError: prior.lastError } : {}),
      status: "pending",
      controller: new AbortController(),
    }

    this.deviceSessions.set(flowId, session)
    this.providerManager.updateStatus(providerId, "connecting")

    void this.pollDeviceFlow(session, {
      deviceCode: json.device_code,
      clientId: meta.clientId,
      tokenUrl: meta.tokenUrl,
      ...(options?.baseURL !== undefined ? { baseURL: options.baseURL } : {}),
      ...(options?.defaultModel !== undefined ? { defaultModel: options.defaultModel } : {}),
    })

    return this.toDeviceView(session)
  }

  getDeviceStatus(providerId: string, flowId: string): DeviceFlowSessionView {
    const session = this.deviceSessions.get(flowId)
    if (!session || session.providerId !== providerId) {
      throw new SidecarRequestError(404, "AUTH_FLOW_NOT_FOUND", `Device flow "${flowId}" not found`)
    }
    return this.toDeviceView(session)
  }

  cancelDeviceAuth(providerId: string, flowId?: string): boolean {
    let cancelledAny = false
    let restoredStatus: ProviderConnectionStatus | undefined
    let restoredError: string | undefined
    for (const session of this.deviceSessions.values()) {
      if (session.providerId === providerId && (flowId === undefined || session.flowId === flowId)) {
        if (session.status === "pending") {
          session.status = "cancelled"
          session.controller.abort()
          cancelledAny = true
          restoredStatus = session.priorStatus
          restoredError = session.priorLastError
        }
      }
    }
    if (cancelledAny && restoredStatus !== undefined) {
      const current = this.providerManager.getRecord(providerId)
      if (current.status === "connecting") {
        this.providerManager.updateStatus(
          providerId,
          restoredStatus,
          restoredError !== undefined ? { lastError: restoredError } : undefined,
        )
      }
    }
    return cancelledAny
  }

  private async pollDeviceFlow(
    session: InternalDeviceSession,
    config: {
      readonly deviceCode: string
      readonly clientId: string
      readonly tokenUrl: string
      readonly baseURL?: string
      readonly defaultModel?: string
    },
  ): Promise<void> {
    try {
      while (!session.controller.signal.aborted && Date.now() < session.expiresAt) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, Math.max(10, Math.round(session.intervalSec * 1000)))
          const onAbort = (): void => {
            clearTimeout(timer)
            resolve()
          }
          session.controller.signal.addEventListener("abort", onAbort, { once: true })
        })

        if (session.controller.signal.aborted) {
          return
        }

        const form = new URLSearchParams({
          grant_type: "urn:ietf:params:oauth:grant-type:device_code",
          device_code: config.deviceCode,
          client_id: config.clientId,
        })

        const response = await this.fetchImpl(config.tokenUrl, {
          method: "POST",
          headers: {
            "Content-Type": "application/x-www-form-urlencoded",
            Accept: "application/json",
          },
          body: form.toString(),
          signal: session.controller.signal,
        })

        const json = (await response.json()) as {
          readonly access_token?: unknown
          readonly refresh_token?: unknown
          readonly expires_in?: unknown
          readonly token_type?: unknown
          readonly error?: unknown
          readonly error_description?: unknown
        }

        if (response.ok && typeof json.access_token === "string" && json.access_token.length > 0) {
          const expiresInSec =
            typeof json.expires_in === "number" && json.expires_in > 0 ? json.expires_in : undefined
          const secret: VaultSecretPayload = {
            accessToken: json.access_token,
            ...(typeof json.refresh_token === "string" ? { refreshToken: json.refresh_token } : {}),
            ...(expiresInSec !== undefined ? { expiresAt: Date.now() + expiresInSec * 1000 } : {}),
            ...(typeof json.token_type === "string" ? { tokenType: json.token_type } : {}),
          }
          const provider = await this.providerManager.completeTokenConnection({
            providerId: session.providerId,
            authMode: "deviceCode",
            secret,
            ...(config.baseURL !== undefined ? { baseURL: config.baseURL } : {}),
            ...(config.defaultModel !== undefined ? { defaultModel: config.defaultModel } : {}),
            oauthClientId: config.clientId,
            oauthTokenUrl: config.tokenUrl,
          })
          session.status = "authorized"
          session.provider = provider
          return
        }

        const errCode = typeof json.error === "string" ? json.error : ""
        if (errCode === "authorization_pending") {
          continue
        }
        if (errCode === "slow_down") {
          session.intervalSec += 5
          continue
        }
        if (errCode === "expired_token") {
          session.status = "expired"
          session.error = "Device authorization code expired"
          this.providerManager.updateStatus(session.providerId, "expired", { lastError: session.error })
          return
        }

        const msg =
          typeof json.error_description === "string"
            ? json.error_description
            : errCode || `Device token polling failed with HTTP ${response.status}`
        session.status = "failed"
        session.error = msg
        this.providerManager.updateStatus(session.providerId, "error", { lastError: msg })
        return
      }

      if (!session.controller.signal.aborted && session.status === "pending") {
        session.status = "expired"
        session.error = "Device authorization code expired"
        this.providerManager.updateStatus(session.providerId, "expired", { lastError: session.error })
      }
    } catch (error: unknown) {
      if (session.controller.signal.aborted) {
        return
      }
      const message = error instanceof Error ? error.message : "Device polling error"
      session.status = "failed"
      session.error = message
      this.providerManager.updateStatus(session.providerId, "error", { lastError: message })
    }
  }

  /**
   * Serialized single-flight proactive refresh called when access token expires within 60 seconds.
   */
  async refreshAccessToken(
    providerId: string,
    secret: VaultSecretPayload,
    record: ProviderConnectionRecord,
  ): Promise<VaultSecretPayload | null> {
    const existingFlight = this.refreshInFlight.get(providerId)
    if (existingFlight !== undefined) {
      return existingFlight
    }

    const flightPromise = (async (): Promise<VaultSecretPayload | null> => {
      if (!secret.refreshToken) {
        if (secret.expiresAt !== undefined && Date.now() >= secret.expiresAt) {
          this.providerManager.updateStatus(providerId, "expired", {
            lastError: "Access token expired and no refresh token is available",
          })
          throw new SidecarRequestError(
            401,
            "PROVIDER_AUTH_EXPIRED",
            `Access token expired for provider "${providerId}"`,
          )
        }
        return secret
      }

      const mode = record.authMode === "deviceCode" ? "deviceCode" : "oauthPkce"
      const def = this.providerManager.getDefinition(providerId)
      const desc = mode === "deviceCode" ? def?.authDescriptor?.deviceCode : def?.authDescriptor?.oauthPkce
      const prefix =
        desc?.envPrefix ??
        `OPENAGENT_${providerId.toUpperCase().replaceAll(/[^A-Z0-9]/g, "_")}_${mode === "oauthPkce" ? "OAUTH" : "DEVICE"}`
      const clientId = record.oauthClientId ?? this.env[`${prefix}_CLIENT_ID`] ?? desc?.clientId
      const tokenUrl = record.oauthTokenUrl ?? this.env[`${prefix}_TOKEN_URL`] ?? desc?.tokenUrl

      if (!clientId || !tokenUrl) {
        return secret
      }

      try {
        const form = new URLSearchParams({
          grant_type: "refresh_token",
          refresh_token: secret.refreshToken,
          client_id: clientId,
        })
        const response = await this.fetchImpl(tokenUrl, {
          method: "POST",
          headers: {
            "Content-Type": "application/x-www-form-urlencoded",
            Accept: "application/json",
          },
          body: form.toString(),
        })

        let errCode = ""
        let payloadJson: Record<string, unknown> = {}
        try {
          payloadJson = (await response.json()) as Record<string, unknown>
          if (typeof payloadJson.error === "string") {
            errCode = payloadJson.error
          }
        } catch (parseErr: unknown) {
          void parseErr
        }

        const isRevoked =
          response.status === 400 ||
          response.status === 401 ||
          errCode === "invalid_grant" ||
          errCode === "expired_token"

        if (isRevoked) {
          await this.providerManager.vault.deleteSecret(providerId)
          this.providerManager.updateStatus(providerId, "expired", {
            lastError: "OAuth refresh token revoked or expired; re-authentication required",
          })
          throw new SidecarRequestError(
            401,
            "PROVIDER_AUTH_EXPIRED",
            `OAuth session expired for "${providerId}"`,
          )
        }

        if (!response.ok || typeof payloadJson.access_token !== "string") {
          const isPastExpiry = secret.expiresAt !== undefined && Date.now() >= secret.expiresAt
          this.providerManager.updateStatus(
            providerId,
            isPastExpiry ? "expired" : "error",
            { lastError: `Token refresh failed with HTTP ${response.status}` },
          )
          throw new SidecarRequestError(
            502,
            "TOKEN_REFRESH_FAILED",
            `Token refresh failed with HTTP ${response.status}`,
          )
        }

        const expiresInSec =
          typeof payloadJson.expires_in === "number" && payloadJson.expires_in > 0
            ? payloadJson.expires_in
            : undefined
        const nextSecret: VaultSecretPayload = {
          accessToken: payloadJson.access_token,
          refreshToken:
            typeof payloadJson.refresh_token === "string" && payloadJson.refresh_token.length > 0
              ? payloadJson.refresh_token
              : secret.refreshToken,
          ...(expiresInSec !== undefined
            ? { expiresAt: Date.now() + expiresInSec * 1000 }
            : secret.expiresAt !== undefined
              ? { expiresAt: secret.expiresAt }
              : {}),
          ...(typeof payloadJson.token_type === "string"
            ? { tokenType: payloadJson.token_type }
            : secret.tokenType !== undefined
              ? { tokenType: secret.tokenType }
              : {}),
        }

        await this.providerManager.vault.setSecret(providerId, nextSecret)
        this.providerManager.updateStatus(providerId, "connected", {
          ...(nextSecret.expiresAt !== undefined ? { expiresAt: nextSecret.expiresAt } : {}),
        })
        return nextSecret
      } catch (error: unknown) {
        if (error instanceof SidecarRequestError) {
          throw error
        }
        const isPastExpiry = secret.expiresAt !== undefined && Date.now() >= secret.expiresAt
        const message = error instanceof Error ? error.message : "Network error during token refresh"
        this.providerManager.updateStatus(providerId, isPastExpiry ? "expired" : "error", {
          lastError: message,
        })
        throw new SidecarRequestError(502, "TOKEN_REFRESH_FAILED", message, { cause: error })
      }
    })()

    this.refreshInFlight.set(providerId, flightPromise)
    try {
      return await flightPromise
    } finally {
      this.refreshInFlight.delete(providerId)
    }
  }

  private cancelProviderFlows(providerId: string): void {
    for (const session of this.oauthSessions.values()) {
      if (session.providerId === providerId && session.status === "pending") {
        session.status = "cancelled"
        session.closeListener(false)
      }
    }
    this.cancelDeviceAuth(providerId)
  }

  disposeAll(): void {
    for (const session of this.oauthSessions.values()) {
      if (session.status === "pending") {
        session.status = "cancelled"
      }
      session.closeListener(true)
    }
    for (const session of this.deviceSessions.values()) {
      if (session.status === "pending") {
        session.status = "cancelled"
        session.controller.abort()
      }
    }
  }

  private toOAuthView(session: InternalOAuthSession): OAuthFlowSessionView {
    return {
      flowId: session.flowId,
      providerId: session.providerId,
      authorizeUrl: session.authorizeUrl,
      redirectUri: session.redirectUri,
      status: session.status,
      ...(session.error !== undefined ? { error: session.error } : {}),
      ...(session.provider !== undefined ? { provider: session.provider } : {}),
    }
  }

  private toDeviceView(session: InternalDeviceSession): DeviceFlowSessionView {
    return {
      flowId: session.flowId,
      providerId: session.providerId,
      userCode: session.userCode,
      verificationUri: session.verificationUri,
      ...(session.verificationUriComplete !== undefined
        ? { verificationUriComplete: session.verificationUriComplete }
        : {}),
      intervalSec: session.intervalSec,
      expiresAt: session.expiresAt,
      status: session.status,
      ...(session.error !== undefined ? { error: session.error } : {}),
      ...(session.provider !== undefined ? { provider: session.provider } : {}),
    }
  }
}
