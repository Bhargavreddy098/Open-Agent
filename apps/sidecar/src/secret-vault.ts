export interface VaultSecretPayload {
  readonly apiKey?: string
  readonly accessToken?: string
  readonly refreshToken?: string
  readonly expiresAt?: number
  readonly tokenType?: string
}

export interface SidecarSecretVault {
  getSecret(providerId: string): Promise<VaultSecretPayload | null>
  setSecret(providerId: string, secret: VaultSecretPayload): Promise<void>
  deleteSecret(providerId: string): Promise<void>
}

export class SecretVaultError extends Error {
  readonly code: string

  constructor(code: string, message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "SecretVaultError"
    this.code = code
  }
}

/**
 * Deterministic in-memory vault used for isolated sidecar unit/integration tests.
 */
export class InMemorySecretVault implements SidecarSecretVault {
  private readonly store = new Map<string, VaultSecretPayload>()

  async getSecret(providerId: string): Promise<VaultSecretPayload | null> {
    return this.store.get(providerId) ?? null
  }

  async setSecret(providerId: string, secret: VaultSecretPayload): Promise<void> {
    this.store.set(providerId, { ...secret })
  }

  async deleteSecret(providerId: string): Promise<void> {
    this.store.delete(providerId)
  }
}

/**
 * Authenticated loopback HTTP client targeting the Rust OS-keychain VaultServer.
 */
export class HttpSecretVault implements SidecarSecretVault {
  private readonly baseUrl: string
  private readonly token: string
  private readonly fetchImpl: typeof globalThis.fetch

  constructor(options: {
    readonly baseUrl: string
    readonly token: string
    readonly fetchImpl?: typeof globalThis.fetch
  }) {
    if (!/^http:\/\/127\.0\.0\.1:\d+\/?$/.test(options.baseUrl)) throw new Error("Invalid vault endpoint")
    this.baseUrl = options.baseUrl.replace(/\/+$/, "")
    this.token = options.token
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch
  }

  async getSecret(providerId: string): Promise<VaultSecretPayload | null> {
    try {
      const response = await this.fetchImpl(`${this.baseUrl}/secrets/${encodeURIComponent(providerId)}`, {
        method: "GET",
        redirect: "error",
        signal: AbortSignal.timeout(10000),
        headers: {
          Authorization: `Bearer ${this.token}`,
        },
      })
      if (!response.ok) {
        throw new SecretVaultError("VAULT_READ_FAILED", `Vault GET failed with HTTP ${response.status}`)
      }
      const data = (await response.json()) as { readonly secret?: VaultSecretPayload | null }
      return data.secret ?? null
    } catch (error: unknown) {
      if (error instanceof SecretVaultError) {
        throw error
      }
      throw new SecretVaultError(
        "VAULT_READ_FAILED",
        error instanceof Error ? error.message : "Failed reading secret from Rust vault",
        { cause: error },
      )
    }
  }

  async setSecret(providerId: string, secret: VaultSecretPayload): Promise<void> {
    try {
      const response = await this.fetchImpl(`${this.baseUrl}/secrets/${encodeURIComponent(providerId)}`, {
        method: "PUT",
        redirect: "error",
        signal: AbortSignal.timeout(10000),
        headers: {
          Authorization: `Bearer ${this.token}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify(secret),
      })
      if (!response.ok) {
        throw new SecretVaultError("VAULT_WRITE_FAILED", `Vault PUT failed with HTTP ${response.status}`)
      }
    } catch (error: unknown) {
      if (error instanceof SecretVaultError) {
        throw error
      }
      throw new SecretVaultError(
        "VAULT_WRITE_FAILED",
        error instanceof Error ? error.message : "Failed storing secret in Rust vault",
        { cause: error },
      )
    }
  }

  async deleteSecret(providerId: string): Promise<void> {
    try {
      const response = await this.fetchImpl(`${this.baseUrl}/secrets/${encodeURIComponent(providerId)}`, {
        method: "DELETE",
        redirect: "error",
        signal: AbortSignal.timeout(10000),
        headers: {
          Authorization: `Bearer ${this.token}`,
        },
      })
      if (!response.ok) {
        throw new SecretVaultError("VAULT_DELETE_FAILED", `Vault DELETE failed with HTTP ${response.status}`)
      }
    } catch (error: unknown) {
      if (error instanceof SecretVaultError) {
        throw error
      }
      throw new SecretVaultError(
        "VAULT_DELETE_FAILED",
        error instanceof Error ? error.message : "Failed deleting secret from Rust vault",
        { cause: error },
      )
    }
  }
}

export const resolveSecretVault = (options?: {
  readonly vault?: SidecarSecretVault
  readonly env?: Readonly<Record<string, string | undefined>>
  readonly fetchImpl?: typeof globalThis.fetch
}): SidecarSecretVault => {
  if (options?.vault !== undefined) {
    return options.vault
  }
  const env = options?.env ?? process.env
  const vaultUrl = env.OPENAGENT_VAULT_URL
  const vaultToken = env.OPENAGENT_VAULT_TOKEN
  if (typeof vaultUrl === "string" && vaultUrl.length > 0 && typeof vaultToken === "string" && vaultToken.length > 0) {
    return new HttpSecretVault({
      baseUrl: vaultUrl,
      token: vaultToken,
      ...(options?.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
  }
  throw new SecretVaultError("VAULT_UNAVAILABLE", "Secure storage unavailable")
}
