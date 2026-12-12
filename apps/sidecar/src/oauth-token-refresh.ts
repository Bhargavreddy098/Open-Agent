import { SidecarRequestError } from "./model-resolver.ts"
import type { ProviderManager } from "./provider-manager.ts"
import type { VaultSecretPayload } from "./secret-vault.ts"
import type { ProviderConnectionRecord } from "./storage.ts"

export const createOAuthTokenRefresher = (
  providerManager: ProviderManager,
  fetchImpl: typeof globalThis.fetch,
  env: Readonly<Record<string, string | undefined>>,
) => {
  const refreshInFlight = new Map<string, Promise<VaultSecretPayload | null>>()

  return async (
    providerId: string,
    secret: VaultSecretPayload,
    record: ProviderConnectionRecord,
  ): Promise<VaultSecretPayload | null> => {
    const existingFlight = refreshInFlight.get(providerId)
    if (existingFlight !== undefined) {
      return existingFlight
    }

    const flightPromise = (async (): Promise<VaultSecretPayload | null> => {
      if (!secret.refreshToken) {
        if (secret.expiresAt !== undefined && Date.now() >= secret.expiresAt) {
          providerManager.updateStatus(providerId, "expired", {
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
      const def = providerManager.getDefinition(providerId)
      const desc = mode === "deviceCode" ? def?.authDescriptor?.deviceCode : def?.authDescriptor?.oauthPkce
      const prefix =
        desc?.envPrefix ??
        `OPENAGENT_${providerId.toUpperCase().replaceAll(/[^A-Z0-9]/g, "_")}_${mode === "oauthPkce" ? "OAUTH" : "DEVICE"}`
      const clientId = record.oauthClientId ?? env[`${prefix}_CLIENT_ID`] ?? desc?.clientId
      const tokenUrl = record.oauthTokenUrl ?? env[`${prefix}_TOKEN_URL`] ?? desc?.tokenUrl

      if (!clientId || !tokenUrl) {
        return secret
      }

      try {
        const form = new URLSearchParams({
          grant_type: "refresh_token",
          refresh_token: secret.refreshToken,
          client_id: clientId,
        })
        const response = await fetchImpl(tokenUrl, {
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
          await providerManager.vault.deleteSecret(providerId)
          providerManager.updateStatus(providerId, "expired", {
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
          providerManager.updateStatus(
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

        await providerManager.vault.setSecret(providerId, nextSecret)
        providerManager.updateStatus(providerId, "connected", {
          ...(nextSecret.expiresAt !== undefined ? { expiresAt: nextSecret.expiresAt } : {}),
        })
        return nextSecret
      } catch (error: unknown) {
        if (error instanceof SidecarRequestError) {
          throw error
        }
        const isPastExpiry = secret.expiresAt !== undefined && Date.now() >= secret.expiresAt
        const message = error instanceof Error ? error.message : "Network error during token refresh"
        providerManager.updateStatus(providerId, isPastExpiry ? "expired" : "error", {
          lastError: message,
        })
        throw new SidecarRequestError(502, "TOKEN_REFRESH_FAILED", message, { cause: error })
      }
    })()

    refreshInFlight.set(providerId, flightPromise)
    try {
      return await flightPromise
    } finally {
      refreshInFlight.delete(providerId)
    }
  }
}
