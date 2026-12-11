import { useCallback, useEffect, useRef, useState } from "react"
import type { ProviderRosterEntry } from "./chat-session.ts"
import type { LoadCatalog } from "./model-catalogs.ts"
import type {
  DeviceStartInput,
  OAuthStartInput,
  SidecarClient,
} from "./transport/sidecar-client.ts"
import type {
  AuthFlowStatus,
  AuthMode,
  DiscoveredModelCatalog,
  ProviderConnectionStatus,
} from "./types/sidecar.ts"

export type ProviderAuthSession =
  | {
      readonly mode: "oauthPkce"
      readonly providerId: string
      readonly flowId: string
      readonly authorizeUrl: string
      readonly redirectUri: string
      readonly status: AuthFlowStatus
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
      readonly error?: string
    }
  | {
      readonly mode: "deviceCode"
      readonly providerId: string
      readonly flowId: string
      readonly userCode: string
      readonly verificationUri: string
      readonly verificationUriComplete?: string
      readonly intervalSec: number
      readonly expiresAt: number
      readonly status: AuthFlowStatus
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
      readonly error?: string
    }

interface ActiveAuthFlight {
  readonly token: symbol
  timer?: ReturnType<typeof setTimeout>
}

export interface UseProviderAuthSessionDeps {
  readonly client: SidecarClient
  readonly reloadProviders: () => Promise<void>
  readonly loadCatalog: LoadCatalog
  readonly onModelsImported: (providerId: string, catalog: DiscoveredModelCatalog) => void
}

export interface ProviderAuthSessionController {
  readonly sessions: Readonly<Partial<Record<string, ProviderAuthSession>>>
  readonly errorsByProvider: Readonly<Partial<Record<string, string>>>
  readonly startOAuthPkce: (
    provider: ProviderRosterEntry,
    options?: OAuthStartInput,
  ) => Promise<Extract<ProviderAuthSession, { readonly mode: "oauthPkce" }>>
  readonly startDeviceAuth: (
    provider: ProviderRosterEntry,
    options?: DeviceStartInput,
  ) => Promise<Extract<ProviderAuthSession, { readonly mode: "deviceCode" }>>
  readonly cancelAuth: (providerId: string) => Promise<void>
  readonly clearProviderSession: (providerId: string) => void
  readonly clearProviderError: (providerId: string) => void
  readonly clearAllSessions: () => void
}

export function useProviderAuthSession({
  client,
  reloadProviders,
  loadCatalog,
  onModelsImported,
}: UseProviderAuthSessionDeps): ProviderAuthSessionController {
  const [sessions, setSessions] = useState<Readonly<Partial<Record<string, ProviderAuthSession>>>>({})
  const [errorsByProvider, setErrorsByProvider] = useState<Readonly<Partial<Record<string, string>>>>(
    {},
  )

  const sessionsRef = useRef(sessions)
  sessionsRef.current = sessions
  const activeFlightsRef = useRef(new Map<string, ActiveAuthFlight>())
  const mountedRef = useRef(true)

  const latestDepsRef = useRef({
    client,
    reloadProviders,
    loadCatalog,
    onModelsImported,
  })
  latestDepsRef.current = {
    client,
    reloadProviders,
    loadCatalog,
    onModelsImported,
  }

  const stopFlight = useCallback((providerId: string): void => {
    const existing = activeFlightsRef.current.get(providerId)
    if (existing?.timer !== undefined) {
      clearTimeout(existing.timer)
    }
    activeFlightsRef.current.delete(providerId)
  }, [])

  const removeSessionState = useCallback((providerId: string): void => {
    if (!mountedRef.current) return
    setSessions((prev) => {
      if (!(providerId in prev)) return prev
      const next = { ...prev }
      delete next[providerId]
      return next
    })
  }, [])

  const setProviderError = useCallback((providerId: string, message: string | undefined): void => {
    if (!mountedRef.current) return
    setErrorsByProvider((prev) => {
      if (message === undefined) {
        if (!(providerId in prev)) return prev
        const next = { ...prev }
        delete next[providerId]
        return next
      }
      return { ...prev, [providerId]: message }
    })
  }, [])

  const schedulePolling = useCallback(
    (session: ProviderAuthSession): void => {
      const providerId = session.providerId
      stopFlight(providerId)

      const token = Symbol(providerId)
      const flight: ActiveAuthFlight = { token }
      activeFlightsRef.current.set(providerId, flight)

      const isFlightCurrent = (): boolean =>
        mountedRef.current && activeFlightsRef.current.get(providerId)?.token === token

      const poll = async (): Promise<void> => {
        if (!isFlightCurrent()) return
        const deps = latestDepsRef.current
        try {
          if (session.mode === "deviceCode") {
            if (Date.now() >= session.expiresAt) {
              stopFlight(providerId)
              removeSessionState(providerId)
              setProviderError(providerId, "Device authorization expired. Start again to get a new code.")
              await deps.reloadProviders()
              return
            }

            const res = await deps.client.getDeviceStatus(providerId, session.flowId)
            if (!isFlightCurrent()) return

            if (res.status === "authorized") {
              stopFlight(providerId)
              removeSessionState(providerId)
              setProviderError(providerId, undefined)
              await deps.reloadProviders()
              if (!mountedRef.current) return
              const catalog = await deps.loadCatalog(providerId, true)
              if (catalog && mountedRef.current) {
                deps.onModelsImported(providerId, catalog)
              }
              return
            }

            if (res.status !== "pending") {
              stopFlight(providerId)
              removeSessionState(providerId)
              if (res.status !== "cancelled") {
                setProviderError(providerId, res.error ?? "Authorization did not complete")
              }
              await deps.reloadProviders()
              return
            }

            const delayMs = Math.max(1000, Math.round(res.intervalSec * 1000))
            flight.timer = setTimeout(() => {
              void poll()
            }, delayMs)
          } else {
            const res = await deps.client.getOAuthStatus(providerId, session.flowId)
            if (!isFlightCurrent()) return

            if (res.status === "authorized") {
              stopFlight(providerId)
              removeSessionState(providerId)
              setProviderError(providerId, undefined)
              await deps.reloadProviders()
              if (!mountedRef.current) return
              const catalog = await deps.loadCatalog(providerId, true)
              if (catalog && mountedRef.current) {
                deps.onModelsImported(providerId, catalog)
              }
              return
            }

            if (res.status !== "pending") {
              stopFlight(providerId)
              removeSessionState(providerId)
              if (res.status !== "cancelled") {
                setProviderError(providerId, res.error ?? "Authorization did not complete")
              }
              await deps.reloadProviders()
              return
            }

            flight.timer = setTimeout(() => {
              void poll()
            }, 400)
          }
        } catch (failure: unknown) {
          if (!isFlightCurrent()) return
          stopFlight(providerId)
          removeSessionState(providerId)
          setProviderError(
            providerId,
            failure instanceof Error ? failure.message : "Could not check authorization status",
          )
        }
      }

      flight.timer = setTimeout(() => {
        void poll()
      }, 50)
    },
    [removeSessionState, setProviderError, stopFlight],
  )

  const startOAuthPkce = useCallback(
    async (
      provider: ProviderRosterEntry,
      options?: OAuthStartInput,
    ): Promise<Extract<ProviderAuthSession, { readonly mode: "oauthPkce" }>> => {
      const deps = latestDepsRef.current
      setProviderError(provider.providerId, undefined)
      const started = await deps.client.startOAuthPkce(provider.providerId, options)

      let parsed: URL
      try {
        parsed = new URL(started.authorizeUrl)
      } catch (err: unknown) {
        await deps.client.cancelOAuth(provider.providerId, started.flowId).catch((cancelErr: unknown) => {
          void cancelErr
        })
        await deps.reloadProviders()
        throw new Error("Authorization URL is invalid", { cause: err })
      }
      if (parsed.protocol !== "https:") {
        await deps.client.cancelOAuth(provider.providerId, started.flowId).catch((cancelErr: unknown) => {
          void cancelErr
        })
        await deps.reloadProviders()
        throw new Error("Authorization URL must use https://")
      }

      const nextSession: Extract<ProviderAuthSession, { readonly mode: "oauthPkce" }> = {
        mode: "oauthPkce",
        providerId: started.providerId,
        flowId: started.flowId,
        authorizeUrl: started.authorizeUrl,
        redirectUri: started.redirectUri,
        status: started.status,
        priorStatus: provider.status,
        priorAuthMode: provider.authMode,
      }

      if (mountedRef.current) {
        setSessions((prev) => ({ ...prev, [provider.providerId]: nextSession }))
        schedulePolling(nextSession)
      }
      await deps.reloadProviders()
      return nextSession
    },
    [schedulePolling, setProviderError],
  )

  const startDeviceAuth = useCallback(
    async (
      provider: ProviderRosterEntry,
      options?: DeviceStartInput,
    ): Promise<Extract<ProviderAuthSession, { readonly mode: "deviceCode" }>> => {
      const deps = latestDepsRef.current
      setProviderError(provider.providerId, undefined)
      const started = await deps.client.startDeviceAuth(provider.providerId, options)

      const nextSession: Extract<ProviderAuthSession, { readonly mode: "deviceCode" }> = {
        mode: "deviceCode",
        providerId: started.providerId,
        flowId: started.flowId,
        userCode: started.userCode,
        verificationUri: started.verificationUri,
        ...(started.verificationUriComplete !== undefined
          ? { verificationUriComplete: started.verificationUriComplete }
          : {}),
        intervalSec: started.intervalSec,
        expiresAt: started.expiresAt,
        status: started.status,
        priorStatus: provider.status,
        priorAuthMode: provider.authMode,
      }

      if (mountedRef.current) {
        setSessions((prev) => ({ ...prev, [provider.providerId]: nextSession }))
        schedulePolling(nextSession)
      }
      await deps.reloadProviders()
      return nextSession
    },
    [schedulePolling, setProviderError],
  )

  const cancelAuth = useCallback(
    async (providerId: string): Promise<void> => {
      const active = sessionsRef.current[providerId]
      stopFlight(providerId)
      removeSessionState(providerId)
      setProviderError(providerId, undefined)
      if (!active) return

      const deps = latestDepsRef.current
      if (active.mode === "deviceCode") {
        await deps.client.cancelDeviceAuth(providerId, active.flowId)
      } else {
        await deps.client.cancelOAuth(providerId, active.flowId)
      }
      await deps.reloadProviders()
    },
    [removeSessionState, setProviderError, stopFlight],
  )

  const clearProviderSession = useCallback(
    (providerId: string): void => {
      stopFlight(providerId)
      removeSessionState(providerId)
      setProviderError(providerId, undefined)
    },
    [removeSessionState, setProviderError, stopFlight],
  )

  const clearProviderError = useCallback(
    (providerId: string): void => {
      setProviderError(providerId, undefined)
    },
    [setProviderError],
  )

  const clearAllSessions = useCallback((): void => {
    for (const providerId of Array.from(activeFlightsRef.current.keys())) {
      stopFlight(providerId)
    }
    if (mountedRef.current) {
      setSessions({})
      setErrorsByProvider({})
    }
  }, [stopFlight])

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      for (const providerId of Array.from(activeFlightsRef.current.keys())) {
        stopFlight(providerId)
      }
    }
  }, [stopFlight])

  return {
    sessions,
    errorsByProvider,
    startOAuthPkce,
    startDeviceAuth,
    cancelAuth,
    clearProviderSession,
    clearProviderError,
    clearAllSessions,
  }
}
